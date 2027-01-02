//! Application bar, the workspace toolbar (tabs and panels) and keyboard shortcuts.

use crate::ui_intent::{Action as CatalogAction, ActionRef, ActionSetPurpose, Availability, Node, NodeId, NodeKind, Priority, UiAction};
use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::present::resolve;
use crate::ui_kit::{self, Container, Edge, Surface};
use egui::{Color32, FontId, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::cmd::state::{self, COMPONENT_COLORS, SURFACE_TYPES, StateOverlay, command_state};
#[cfg(test)]
use solidcraft_engine::cmd::state::{PERSISTENT_COMMANDS, persistent_command};

use crate::ribbon::{self, BUTTON_MIN_WIDTH, ButtonSize, GROUP_HEIGHT, ICON_GROUP_HEIGHT};
use crate::{SolveApp, app_bar};
use solidcraft_theme::Tokens;

pub use crate::workspace::TABS;

/// Planned Drawing tools stay unavailable to the engine, but reviewed option layouts can open.
/// Execution availability remains entirely owned by the engine command.
pub(crate) fn can_start(app: &SolveApp, info: &solidcraft_engine::CommandInfo) -> bool {
    info.enabled || (crate::drawing_workspace::active(app) && crate::drawing_workspace::can_open_options(info.id))
}

/// A planned Drawing tool with a working options panel is a working tool, drawn and described as
/// one. Only a planned tool that opens nothing yet is faded and says it is coming soon.
pub(crate) fn coming_soon(app: &SolveApp, command: &solidcraft_engine::CommandSpec) -> bool {
    command.planned.is_some() && !(crate::drawing_workspace::active(app) && crate::drawing_workspace::can_open_options(command.id))
}

/// Accent for a tab or a panel with a more specific semantic role.
fn panel_accent(t: &Tokens, tab: &str, panel: &str) -> Color32 {
    if panel == "CONSTRAIN" {
        return t.glyph_text;
    }
    crate::workspace::tab_accent(t, tab).color
}

/// Panels shown on each tab (in order). Commands come from the registry by (tab, panel).
pub fn panels(tab: &str) -> Vec<&'static str> {
    crate::workspace::panels(tab)
}

/// The groups that leave what is open (the sketch, the active component, the edit), pinned at
/// the ribbon's right end when last: labelled Exit, their own buttons never shown pressed.
pub(crate) fn exit_panel(tab: &str, panel: &str) -> bool {
    matches!((tab, panel), ("MODEL", "ACTIVE COMPONENT" | "FINISH EDITING")) || crate::environment::is_finish_panel(tab, panel)
}

/// Whether a panel of `tab` is on the ribbon now: an exit group only while there is something
/// to leave.
pub(crate) fn panel_shown(app: &SolveApp, tab: &str, panel: &str) -> bool {
    match (tab, panel) {
        ("MODEL", "ACTIVE COMPONENT") => app.session.active_component != 0,
        ("MODEL", "FINISH EDITING") => app.edit_in_place.active.is_some(),
        // Finish and Cancel only while Annotate mode is open: with no tool run there is nothing to end (#28812).
        ("ANNOTATE", "FINISH ANNOTATE") => app.session.annotating(),
        _ => true,
    }
}

pub use crate::ribbon::TAB_ROW_HEIGHT;
pub const RIBBON_HEIGHT: f32 = TAB_ROW_HEIGHT + GROUP_HEIGHT + 1.0;
pub(crate) const WORKSPACE_WIDTH: f32 = 88.0;

/// The same height drives shell reservations and ribbon painting in either layout.
pub(crate) fn ribbon_height(labels: bool) -> f32 {
    if labels { RIBBON_HEIGHT } else { TAB_ROW_HEIGHT + ICON_GROUP_HEIGHT + 1.0 }
}

/// The commands a panel's drop-down (or its » submenu) lists: its own, then any button moved
/// into it from another panel.
pub(crate) fn menu_commands(
    cmds: &[&'static solidcraft_engine::CommandSpec],
    shown: &[&'static solidcraft_engine::CommandSpec],
) -> Vec<&'static solidcraft_engine::CommandSpec> {
    let mut out = cmds.to_vec();
    for c in shown {
        if !out.iter().any(|o| o.id == c.id) {
            out.push(*c);
        }
    }
    out
}

/// The command whose tool or dialog is open right now, shown pressed in the toolbar.
fn running_command(app: &SolveApp) -> Option<String> {
    match (&app.tool, &app.dialog) {
        (Some(tool), _) => Some(tool.cmd.to_string()),
        // Create Sketch never lands in last_command (it is not repeatable).
        (None, Some(d)) if matches!(d.kind, crate::dialogs::Kind::Sketch) => Some("sketch.create".to_string()),
        (None, Some(_)) => app.last_command.as_ref().map(|(id, _)| id.clone()),
        _ => None,
    }
}

/// A window or panel with a place of its own, open beside the tool and the command dialog (one
/// each): Parameters beside Extrude. While it is open the buttons of `commands`, which open it,
/// show pressed, and one of them clicked again closes it as its close button does.
struct OpenWindow {
    commands: &'static [&'static str],
    open: fn(&SolveApp) -> bool,
    close: fn(&mut SolveApp),
}

/// The windows and panels a command opens in a place of its own. A panel that moves into the
/// panel runtime keeps its row here, with the panel's visibility as `open`.
const OPEN_WINDOWS: &[OpenWindow] = &[
    OpenWindow { commands: &["parameters.change"], open: crate::params_dialog::is_open, close: crate::params_dialog::close },
    OpenWindow {
        commands: &["document.metadata", "document.metadata.set"],
        open: |app| app.design_properties.as_ref().is_some_and(|d| !d.edits_component()),
        close: |app| app.design_properties = None,
    },
    OpenWindow { commands: &["sketch.inspect"], open: |app| app.sketch_report.is_some(), close: |app| app.sketch_report = None },
    OpenWindow { commands: &["document.inspect"], open: |app| app.design_report.is_some(), close: |app| app.design_report = None },
    OpenWindow { commands: &["view.parts_library"], open: |app| app.preferences.library_open, close: |app| app.preferences.library_open = false },
    OpenWindow {
        commands: &["view.shots_strip"],
        open: |app| app.preferences.render_shots_strip,
        close: |app| {
            let _ = app.run("view.shots_strip", json!({"visible": false}));
        },
    },
];

/// The window of [`OPEN_WINDOWS`] that command `id` opened and that is open now.
fn open_window(app: &SolveApp, id: &str) -> Option<&'static OpenWindow> {
    OPEN_WINDOWS.iter().find(|w| w.commands.contains(&id) && (w.open)(app))
}

pub(crate) fn state_overlay(app: &SolveApp) -> StateOverlay {
    StateOverlay {
        running: running_command(app),
        open: OPEN_WINDOWS.iter().filter(|w| (w.open)(app)).flat_map(|w| w.commands.iter().map(|id| (*id).to_owned())).collect(),
    }
}

/// Query the engine with the same live facts supplied to the ribbon.
#[cfg(test)]
pub(crate) fn shows_pressed(app: &SolveApp, id: &str) -> bool {
    command_state(&app.session, &state_overlay(app), id).pressed
}

/// An application-bar chip for something on offer (Update) at the right of `span` (the bar's free
/// space), drawn by the kit's one chip painter like Donate and Discord: accent-filled (outlined on
/// the bar when `quiet`, for a notice such as Managed by), with `icon` and the first of `labels`
/// that fits (a round icon chip when none does or `labeled` is false). Every label but the last
/// also leaves `keep` points of the span free (for the document tabs). None when even the icon
/// doesn't fit: it never covers the bar's other buttons. `handle` names it for scenarios.
pub(crate) fn offer_pill(
    ui: &mut egui::Ui,
    span: Rect,
    labeled: bool,
    labels: &[&str],
    keep: f32,
    icon: &str,
    handle: &str,
    quiet: bool,
) -> Option<(Rect, egui::Response)> {
    let t = Tokens::get();
    let last = labels.len().saturating_sub(1);
    let label = labels.iter().enumerate().filter(|_| labeled).find_map(|(i, text)| {
        let width = app_bar::chip_width(ui.ctx(), Some(text));
        let room = if i < last { span.width() - keep } else { span.width() };
        (width <= room).then_some((*text, width))
    });
    let width = label.map_or(app_bar::ITEM_HEIGHT, |(_, w)| w);
    if width > span.width() {
        return None;
    }
    let rect = Rect::from_min_size(pos2(span.right() - width, span.center().y - app_bar::ITEM_HEIGHT / 2.0), vec2(width, app_bar::ITEM_HEIGHT));
    let response = ui.interact(rect, ui.scope_id().with(("sc_offer_pill", handle)), Sense::click());
    let name = label.map(|(text, _)| text).or(labels.first().copied()).unwrap_or_default().to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
    let chip = Rect::from_center_size(rect.center(), vec2(label.map_or(app_bar::PILL_HEIGHT, |(_, w)| w), app_bar::PILL_HEIGHT));
    crate::scenario::publish_target(handle, chip);
    let lift = ui.ctx().animate_bool_with_time(ui.scope_id().with(("sc_offer_lift", handle)), response.hovered() || response.has_focus(), 0.1);
    let fill = if quiet { egui::Color32::TRANSPARENT } else { t.accent };
    let ink = if quiet { t.app_bar_text } else { t.on_accent };
    app_bar::paint_chip_with_ink(ui, chip, fill, ink, icon, label.map(|(text, _)| text), lift, 0.0);
    if quiet {
        ui.painter().rect_stroke(chip, app_bar::ITEM_PILL_RADIUS, Stroke::new(1.0, t.app_bar_separator), egui::StrokeKind::Inside);
    }
    if response.has_focus() {
        app_bar::paint_focus(ui.painter(), chip, app_bar::ITEM_PILL_RADIUS);
    }
    Some((chip, response))
}

/// The application bar's height: the window's title bar on desktop builds.
pub use crate::app_bar::HEIGHT as APP_BAR_HEIGHT;

/// Where the application bar puts command search, Report a bug and the version: chosen by the
/// app that hosts the UI ([`SolveApp::header`]) before the first frame. The default is the
/// desktop layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderLayout {
    pub search: SearchPlace,
    pub report: ReportButton,
    pub version: VersionPlace,
}

impl HeaderLayout {
    /// Search in the ribbon's tab row, a labelled Report a bug, the version in the bar.
    pub const DESKTOP: HeaderLayout = HeaderLayout { search: SearchPlace::Ribbon, report: ReportButton::Labelled, version: VersionPlace::Header };
    /// Search in the bar beside Settings, Report a bug as an icon, the version in the Help menu.
    pub const COMPACT: HeaderLayout = HeaderLayout { search: SearchPlace::Header, report: ReportButton::Icon, version: VersionPlace::HelpMenu };
}

/// Where the closed command search field sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchPlace {
    /// At the right end of the ribbon's tab row.
    #[default]
    Ribbon,
    /// In the application bar, immediately left of Settings; just its magnifier when the bar is
    /// short of room. The ribbon keeps it where the bar has no Settings button of its own (a
    /// system File menu) or is not shown (an embedded view).
    Header,
}

/// How the application bar shows Report a bug.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReportButton {
    /// A button with its label when there is room for it (the icon alone otherwise).
    #[default]
    Labelled,
    /// Always the icon alone, drawn like Settings and Help; its name stays the tooltip and the
    /// accessible label.
    Icon,
}

/// Where the version is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VersionPlace {
    /// At the application bar's right end, linking to the release notes.
    #[default]
    Header,
    /// As a row of the Help menu, opening the release notes.
    HelpMenu,
}

/// The closed search field goes in the application bar rather than the ribbon.
pub(crate) fn search_in_header(app: &SolveApp) -> bool {
    app.header.search == SearchPlace::Header && !app.embedded && !app.embed_editor
}

/// Where SolidCraft's application bar publishes its parts (scripts and scenarios use these names;
/// `appbar:folder` and `tab:home` are kept for scripts written against the former folder button
/// and Home tab).
const APP_BAR_HANDLES: app_bar::Handles<'static> = app_bar::Handles {
    home: &["appbar:home", "titlebar:home", "tab:home"],
    home_rect: &["titlebar:home", "appbar:home"],
    file: &["appbar:file", "appbar:folder"],
    file_rect: &["appbar:file"],
    button: &["appbar:", "titlebar:"],
    separator: "titlebar:separator:",
    search: "titlebar:search",
    report: "titlebar:report",
    pill: "titlebar:",
    settings: "titlebar:preferences",
    version: "titlebar:version",
};

pub fn app_bar(app: &mut SolveApp, ui: &mut egui::Ui) {
    let preview_layout = crate::app_bar_custom::preview(app, ui.ctx());
    let customizing = app.toolbar_custom.app_bar_customizing;
    let bar_height = crate::app_bar::height(customizing);
    crate::plugin_slots::set_context(app, ui.ctx());
    crate::plugin_slots::refresh(app);
    let t = Tokens::get();
    let app_bar = Container::new(ui.ctx(), Surface::ApplicationBar).edge("sc_appbar", Edge::Top);
    let frame = Container::new(ui.ctx(), Surface::ApplicationBar).edge_frame(t.app_bar);
    Container::new(ui.ctx(), Surface::ApplicationBar).show_edge(ui, app_bar.exact_size(bar_height).show_separator_line(false), frame, |ui| {
        let r = ui.max_rect();
        // The bar is the window's title bar: its empty space moves the window, the traffic lights
        // or the caption buttons take its ends. In full screen macOS shows the traffic lights in
        // its own title bar that slides down over the window, not in the bar: no room for them.
        let fullscreen = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
        let chrome = crate::window_chrome::TitleBar {
            traffic_lights: app.integrated_titlebar && !fullscreen,
            caption_buttons: app.custom_titlebar,
            hide_caption_buttons: !app.preferences.show_window_controls,
        };
        let action = chrome.show(ui, r, |ui, content| {
            // While a file loads the design waits: no menus or commands from the bar.
            let idle = !app.file_load_holds();
            // Save, Undo and Redo use the same actions as the File menu and shortcuts.
            let shown = design_shown(app) && idle;
            // The keys as the platform names them (Cmd on macOS); Redo has two (#12902).
            let tip = |id: &str, keys: &[&str]| {
                let label = app.tr_by_id(id);
                let keys = keys.iter().map(|key| crate::ui_kit::chord_label(key)).collect::<Vec<_>>().join(", ");
                if shown { format!("{label} ({keys})") } else { tr!("ui.needs_design", command = label) }
            };
            let (undo_keys, redo_keys) = (crate::keymap::keys(app, "edit.undo"), crate::keymap::keys(app, "edit.redo"));
            let (undo_keys, redo_keys): (Vec<&str>, Vec<&str>) =
                (undo_keys.iter().map(String::as_str).collect(), redo_keys.iter().map(String::as_str).collect());
            let (save_tip, undo_tip, redo_tip) = (tip("ui.save", &["Ctrl+S"]), tip("ui.undo", &undo_keys), tip("ui.redo", &redo_keys));
            let prefs_tip = format!("{} ({})", tr!(app, "ui.preferences"), crate::ui_kit::chord_label("Ctrl+,"));
            let version = format!("v{}", crate::update::current_version());
            let url = crate::update::release_notes_url(crate::update::current_version(), crate::update::release_build());
            let file_open = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false));
            let undo_tip = model_history_tip(app, &app.session.undo, undo_tip, shown);
            let redo_tip = model_history_tip(app, &app.session.redo, redo_tip, shown);
            let quick_ids: Vec<_> =
                app.toolbar_custom.quick_access.iter().filter(|id| solidcraft_engine::find_command(id).is_some()).map(String::as_str).collect();
            let action = |id, icon, tip, enabled, wide_only| app_bar::BarButton { id, icon, tip, enabled, narrow: true, wide_only };
            let palette_shortcut = crate::keymap::display_for(app, "ui.palette");
            // Narrow windows retain Save; Undo and Redo remain available from their shortcuts and menus.
            let bar = app_bar::AppBar {
                items: Some(&preview_layout),
                quick_ids: &quick_ids,
                mark: &|painter, at| solidcraft_look::glyphs::brand_mark(painter, at),
                name: "SolidCraft",
                leading: crate::parts_library::available(app).then_some(vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT)),
                home: app_bar::BarButton { id: "home", icon: "home", tip: tr!(app, "ui.start_page"), enabled: idle, narrow: false, wide_only: false },
                file: tr!(app, "ui.file"),
                file_open,
                actions: vec![
                    action("save", "save", &save_tip, shown, false),
                    action("undo", "undo", &undo_tip, shown, true),
                    action("redo", "redo", &redo_tip, shown, true),
                ],
                quick: quick_ids.len(),
                help: app_bar::BarButton { id: "help", icon: "help", tip: tr!(app, "ui.help"), enabled: true, narrow: false, wide_only: false },
                settings: app_bar::BarButton { id: "settings", icon: "settings", tip: &prefs_tip, enabled: true, narrow: false, wide_only: false },
                report: app_bar::Report {
                    label: tr!("ui.report_a_bug"),
                    tip: if crate::issue_report::ticket::enabled(app) {
                        tr!("report.pill_tip")
                    } else {
                        solidcraft_ui_text::tr_label("Report a bug — review a screenshot and open a GitHub draft")
                    },
                    icon_only: app.header.report == ReportButton::Icon,
                },
                pills: crate::links::pills(app, true)
                    .into_iter()
                    .map(|p| app_bar::Pill { hide_tip: tr!(app, "app_bar.hide_tip"), ink: t.app_bar_text, ..p })
                    .collect(),
                search: search_in_header(app) && design_shown(app),
                search_shortcut: palette_shortcut.as_deref(),
                assistant: crate::agent_chat::app_bar_button_shown(app),
                version: (app.header.version == VersionPlace::Header).then_some(app_bar::Version { text: &version, url: &url }),
                handles: APP_BAR_HANDLES,
            };
            let measure = |text: &str| app_bar::chip_width(ui.ctx(), Some(text));
            let offers = app_bar::Offers {
                update: crate::update::pill_text(app).map(|text| measure(&text)),
                managed: app.policy.managed_by().map(|label| measure(&label)),
            };
            let card_shapes = customizing.then(|| [ui.painter().add(egui::Shape::Noop), ui.painter().add(egui::Shape::Noop)]);
            let mut out = ui
                .add_enabled_ui(!customizing, |ui| {
                    if customizing {
                        ui.set_opacity(1.0);
                    }
                    app_bar::show_with_offers(ui, &bar, r, content, offers)
                })
                .inner;
            fill_overflow_rows(app, &mut out.overflow_items, shown);
            if let Some(action) = app_bar::overflow_menu(ui.ctx(), &out.overflow_items, out.overflow_button) {
                out.actions.push(action);
            }
            if let Some(rect) = out.leading {
                if customizing {
                    let response = ui.interact(rect, ui.scope_id().with("documents_preview"), egui::Sense::hover());
                    app_bar::paint_item(ui, rect, app_bar::Control::Documents, &response, app_bar::item_opacity(ui.ctx(), "documents"), "documents");
                    crate::scenario::publish_target("library:toggle", rect);
                } else {
                    // Keep the parts library button's own interaction, tooltip and focus, while the
                    // shared bar renderer owns the same shape in the bar and tray.
                    let id = ui.scope_id().with("document_browser_toggle");
                    let available = app_bar::interaction_only(ui, |ui| crate::parts_library::app_bar_toggle(app, ui, rect));
                    if available && let Some(response) = ui.ctx().read_response(id) {
                        app_bar::paint_item(ui, rect, app_bar::Control::Documents, &response, 1.0, "documents");
                    }
                }
            }
            ui.ctx().data_mut(|d| {
                d.insert_temp(egui::Id::unique("sc_file_menu_x"), out.file.left());
                d.insert_temp(egui::Id::unique("sc_file_menu_anchor"), out.file);
            });
            let editing = customizing;
            if editing {
                out.actions.clear();
            }
            for action in &out.actions {
                match action {
                    app_bar::BarAction::Home => app.home.show(app.session.revision),
                    app_bar::BarAction::File { .. } => {
                        app.ui.palette_open = false;
                        app.plugin_menu.open = false;
                        let ctx = ui.ctx().clone();
                        let open = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false));
                        let pass = ctx.cumulative_pass_nr();
                        // The File button toggles the menu. Remember the pass it opened on so the same
                        // click isn't also treated as a click outside the menu (which would close it at once).
                        ctx.data_mut(|d| {
                            d.insert_temp(egui::Id::unique("sc_file_menu"), !open);
                            d.insert_temp(egui::Id::unique("sc_file_menu_opened"), pass);
                        });
                    }
                    app_bar::BarAction::Button { id } => match id.as_str() {
                        "save" => save(app),
                        "undo" => FileAction::Undo.run(app),
                        "redo" => FileAction::Redo.run(app),
                        "settings" => crate::prefs::open_at(app, 0),
                        _ => {}
                    },
                    app_bar::BarAction::Help { x } => {
                        app.help.menu = !app.help.menu;
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::unique("sc_help_opened"), true);
                            d.insert_temp(egui::Id::unique("sc_help_anchor"), *x);
                        });
                    }
                    app_bar::BarAction::Report => crate::help::run(app, &ui.ctx().clone(), "report"),
                    app_bar::BarAction::Pill { id } => {
                        crate::links::run(ui.ctx(), id);
                    }
                    app_bar::BarAction::HidePill { id } => {
                        // `run` refuses a pill the organization's policy shows, and says why.
                        crate::app_bar_custom::run(app, &json!({"item":if id == "kofi" { "donate" } else { id },"action":"hide"}));
                    }
                    app_bar::BarAction::Version => ui.ctx().open_url(egui::OpenUrl::new_tab(&url)),
                    app_bar::BarAction::App { id } => run_overflow_control(app, id),
                }
            }
            quick_access_bar(app, ui, r, &out.quick_slots, shown);
            if search_in_header(app) {
                // Overflow must clear the previous frame's anchor, or the search editor would
                // still paint over the controls that have taken its old slot.
                ui.ctx().data_mut(|d| {
                    let id = egui::Id::unique("sc_ribbon_search");
                    d.remove::<Rect>(id);
                    if let Some(search) = out.search {
                        d.insert_temp(id, search);
                    }
                });
            }
            // Transient Update and Managed by controls follow the saved End items.
            let _ = draw_bar_offers(app, ui, &out);
            let tabs_end = out.tabs_end;
            // Narrow title bars can fit only part of the tab strip. Its hit regions must not
            // extend into the persistent report and window controls.
            let tabs_rect = Rect::from_min_max(pos2(out.tabs_start.min(tabs_end), r.top()), pos2(tabs_end, r.bottom()));
            let mut tabs_ui = ui.new_child(egui::UiBuilder::new().max_rect(tabs_rect));
            tabs_ui.set_clip_rect(tabs_rect.intersect(ui.clip_rect()));
            app_bar::paint_motion(&mut tabs_ui, "tabs", tabs_rect, |ui| {
                ui.add_enabled_ui(!customizing, |ui| {
                    if customizing {
                        ui.set_opacity(0.55);
                    }
                    crate::documents::tabs(app, ui, r, out.tabs_start, tabs_end);
                });
            });
            if let Some(at) = out.assistant {
                assistant_button(app, ui, at);
            }
            if let Some(shapes) = card_shapes {
                crate::app_bar_custom::backing(ui, content, &out, shapes);
            }
            crate::app_bar_custom::bar(app, ui, content, &out);
            crate::app_bar_custom::menu(app, ui, content, &out);
        });
        if customizing && let Some(captions) = chrome.layout(r).captions {
            ui.painter().rect_filled(captions, 0, t.app_bar.gamma_multiply(0.45));
        }
        if ui.input(|i| i.pointer.secondary_clicked())
            && let Some(at) = ui.input(|i| i.pointer.interact_pos())
            && ui.rect_contains_pointer(r)
            && !chrome.layout(r).content.contains(at)
        {
            crate::context_menu::open_for(app, at, crate::context_menu::Target::AppBar { id: Some("captions".into()) });
        }
        if let Some(action) = action {
            crate::titlebar::run(app, ui.ctx(), action);
        }
    });
    file_menu(app, ui.ctx());
    crate::plugin_menu::menu(app, &ui.ctx().clone());
    let help_x = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::unique("sc_help_anchor")).unwrap_or(300.0));
    crate::help::show(app, &ui.ctx().clone(), pos2(help_x - 14.0, APP_BAR_HEIGHT));
}

/// Reserved slots keep the tab minimum in the layout, so their labels need no second tab allowance.
fn draw_bar_offers(app: &mut SolveApp, ui: &mut egui::Ui, out: &app_bar::BarOut) -> (Option<Rect>, Option<Rect>) {
    let update = crate::update::pill_text(app).and_then(|full| {
        let labels = [full.as_str(), tr!("update.button")];
        let (rect, response) = app_bar::paint_motion(ui, "offered", out.offer, |ui| {
            offer_pill(ui, out.offer, out.offer_labeled, &labels, 0.0, "update", "titlebar:update", false)
        })?;
        if response.backing_on_hover_text(&full).clicked() {
            run_overflow_control(app, "offered");
        }
        Some(rect)
    });
    let badge = app.policy.managed_by().zip(out.managed).and_then(|(full, span)| {
        let labels = [full.as_str(), tr!("policy.managed_short")];
        let (rect, response) = app_bar::paint_motion(ui, "managed", span, |ui| {
            offer_pill(ui, span, out.managed_labeled, &labels, 0.0, "briefcase", "titlebar:managed", true)
        })?;
        if response.backing_on_hover_text(format!("{full}\n{}", tr!("policy.managed_tip"))).clicked() {
            run_overflow_control(app, "managed");
        }
        Some(rect)
    });
    (update, badge)
}

/// Closed bar search shares item displacement; an open/closing command sheet stays anchored.
pub(crate) fn command_search(app: &mut SolveApp, ctx: &egui::Context) {
    let anchor = ctx
        .data(|data| data.get_temp::<Rect>(egui::Id::unique("sc_ribbon_search")))
        .filter(|rect| rect.top() >= 0.0 && rect.bottom() <= app_bar::HEIGHT);
    let closed = !crate::shortcut_box::open_here(app)
        && egui::containers::AreaState::load(ctx, egui::Id::unique("sc_sbox")).is_none_or(|area| area.rect().height() <= app_bar::HEIGHT);
    if let Some(rect) = anchor.filter(|_| closed) {
        let layers = [egui::Order::Background, egui::Order::Foreground].map(|order| egui::LayerId::new(order, egui::Id::unique("sc_sbox")));
        app_bar::paint_layers_motion(ctx, "search", rect, &layers, || crate::shortcut_box::show(app, ctx));
    } else {
        crate::shortcut_box::show(app, ctx);
    }
}

/// Complete host-owned menu rows without changing the kit's bar order.
fn fill_overflow_rows(app: &SolveApp, rows: &mut [app_bar::OverflowItem], shown: bool) {
    for row in rows {
        match row.id.as_str() {
            "offered" => {
                row.label = tr!(app, "update.button").to_string();
                row.icon = "update".to_string();
                row.enabled = crate::update::offered(app).is_some();
            }
            "managed" => {
                row.label = app.policy.managed_by().unwrap_or_else(|| tr!(app, "policy.managed_short").to_string());
                row.icon = "briefcase".to_string();
            }
            "assistant" => {
                row.label = tr!(app, "ui.assistant").to_string();
                row.icon = "assistant".to_string();
            }
            "search" => {
                row.label = tr!(app, "cmd.ui.palette").to_string();
                row.icon = "zoom".to_string();
            }
            "leading" => {
                row.label = crate::parts_library::toggle_label(app).to_string();
                row.icon = "document_browser".to_string();
            }
            _ => {
                if let Some(command) = row
                    .id
                    .strip_prefix("quick:")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| app.toolbar_custom.quick_access.iter().filter_map(|id| solidcraft_engine::find_command(id)).nth(i))
                {
                    let info = command.info(&app.session);
                    row.label = app.tr_command(command.id, info.label).to_string();
                    row.icon = info.icon.to_string();
                    row.enabled = shown && info.enabled;
                }
            }
        }
    }
}

fn run_overflow_control(app: &mut SolveApp, id: &str) {
    match id {
        "offered" => {
            if crate::update::offered(app).is_some() {
                app.updater.open = !app.updater.open;
            }
        }
        "managed" => crate::prefs::open_at(app, 0),
        "assistant" => crate::agent_chat::toggle(app),
        "search" => app.start("ui.palette"),
        "leading" => crate::parts_library::toggle(app),
        _ => {
            if let Some(command) = id
                .strip_prefix("quick:")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| app.toolbar_custom.quick_access.iter().filter_map(|id| solidcraft_engine::find_command(id)).nth(i))
                && !end_running_tool(app, command.id)
            {
                app.start_pinned(command.id, None);
            }
        }
    }
}

/// File, edit and application actions shared by the in-window and native menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileAction {
    /// Create a design using the document lifecycle.
    New,
    /// Make a drawing of the open design and show its first sheet in Drawing.
    NewDrawing,
    /// A new design saved as a part (`.scprt`): Linked design.
    NewPart,
    /// A new design saved as an assembly (`.scasm`): Linked design.
    NewAssembly,
    /// Pick a part or assembly file and keep a new drawing of it in a drawing file (`.scdwg`).
    NewDrawingFile,
    /// Pick a design or an exchange file to open.
    Open,
    /// Save the active design, asking for a path when needed.
    Save,
    /// Save the active design under another name.
    SaveAs,
    /// Save every open design that has unsaved changes and a writable file path.
    SaveAll,
    /// Undo the active design's last command.
    Undo,
    /// Redo the active design's last undone command.
    Redo,
    /// Read the active design again from its file, dropping its unsaved changes after asking.
    Revert,
    /// Save a JSON design using the existing save-as flow.
    SaveJson,
    /// Check the signatures of the active design's saved file.
    VerifySignature,
    /// Export through the format-specific export command.
    Export(&'static str),
    /// Open the mesh export dialog with the selected format.
    ExportMesh(&'static str),
    /// Start an existing interactive command.
    Command(&'static str),
    /// Open an entry from the recent-design list.
    OpenRecent(String),
    /// Clear recent designs and their last-opened dates.
    ClearRecent,
    /// Show the application's preferences.
    Settings,
    /// Show the keyboard shortcut editor.
    Shortcuts,
    /// Toggle the agent chat panel.
    AgentChat,
    /// Request application exit, checking for unsaved documents.
    Quit,
}

/// Whether Undo and Redo have something to take back and to bring back: the Form's own steps
/// while a Form is edited, as that is where `edit.undo` and `edit.redo` go, else the design's.
pub(crate) fn undo_redo_available(app: &SolveApp) -> (bool, bool) {
    let (undo, redo) = match &app.session.forms_prototype {
        Some(form) => {
            let (undo, redo) = form.history_available();
            (undo || crate::forms_prototype::can_undo_insert_point(app), redo)
        }
        None => (!app.session.undo.is_empty(), !app.session.redo.is_empty()),
    };
    // A command that waits for a weld's bead is taken back first, and brought back first.
    (undo || crate::weld_wait::can_take_back(app), redo || crate::weld_wait::can_redo(app))
}

impl FileAction {
    /// Whether this action is available in the current document, picker and report state.
    pub fn enabled(&self, app: &SolveApp) -> bool {
        let needs_design = matches!(
            self,
            Self::NewDrawing
                | Self::Save
                | Self::SaveAs
                | Self::SaveAll
                | Self::Revert
                | Self::Undo
                | Self::Redo
                | Self::ExportMesh(_)
                | Self::Command(_)
                | Self::VerifySignature
        ) || matches!(self, Self::Export(extension) if *extension != "json");
        // An open bug report describes the designs as they are, and a window opened behind it
        // covers it (#7188). Quit too, as behind any modal window: it would switch to a design
        // with unsaved changes under the report, and ask about it where it can't be answered.
        let behind_report = app.issue_report.draft.is_some();
        let available = match self {
            Self::NewDrawing => app.session.doc.has_something_to_draw(),
            Self::Undo => undo_redo_available(app).0,
            Self::Redo => undo_redo_available(app).1,
            Self::ClearRecent => !app.home.recent.is_empty(),
            Self::VerifySignature => app.session.path.is_some() && app.verifying.is_none(),
            Self::Revert => app.session.path.is_some(),
            Self::AgentChat => crate::agent_chat::app_bar_button_shown(app),
            Self::Command("document.metadata") => app.session.forms_prototype.is_none(),
            _ => true,
        };
        // An open dialog's picks and handle drags go back with Undo before the design does.
        let available = available
            || match self {
                Self::Undo => crate::dialog_drag_undo::offers(app, true),
                Self::Redo => crate::dialog_drag_undo::offers(app, false),
                _ => false,
            };
        !app.file_picker_busy() && !app.file_load_holds() && !behind_report && (!needs_design || design_shown(app)) && available
    }

    /// Whether the native menu offers this action: while a widget has keyboard focus (a report's
    /// text field too), its Undo and Redo go to that widget instead of the design.
    pub fn menu_enabled(&self, app: &SolveApp, keyboard_focus: bool) -> bool {
        self.enabled(app) || (matches!(self, Self::Undo | Self::Redo) && keyboard_focus && !app.file_picker_busy() && !app.file_load_holds())
    }

    /// Execute through the same document, save-job and preferences paths as the toolbar.
    pub fn run(&self, app: &mut SolveApp) {
        if !self.enabled(app) {
            return;
        }
        match self {
            Self::New => crate::documents::new_design(app),
            Self::NewDrawing => new_drawing(app),
            Self::NewPart => crate::new_linked::new_part(app),
            Self::NewAssembly => crate::new_linked::new_assembly(app),
            Self::NewDrawingFile => crate::new_linked::new_drawing_file(app),
            Self::Open => app.pick_open_file(),
            Self::Save => save(app),
            Self::SaveAs => save_as(app),
            Self::SaveAll => save_all(app),
            // An open dialog's last pick or drag, or a spline's last point while it is placed, goes
            // back first, as with Ctrl+Z.
            Self::Undo => {
                if !crate::dialog_drag_undo::button(app, true) && !crate::tools::undo_spline_point(app) {
                    app.undo_or_redo("edit.undo");
                }
            }
            Self::Redo => {
                if !crate::dialog_drag_undo::button(app, false) {
                    app.undo_or_redo("edit.redo");
                }
            }
            Self::SaveJson => save_as_with_extension(app, "json"),
            Self::Revert => crate::documents::revert(app),
            Self::VerifySignature => {
                crate::verify_job::start(app);
            }
            Self::Export(extension) => export(app, extension),
            Self::ExportMesh(format) => crate::dialogs_save_mesh::start_with_format(app, format),
            Self::Command(command) => app.start(command),
            Self::OpenRecent(path) => crate::home::open_recent(app, path),
            Self::ClearRecent => {
                // Remembered as removed, as "Remove from list" does, so the web build, which lists
                // its stored designs again after each reload, does not list them. Not through
                // `HomeState::forget`: that also drops each design's security-scoped bookmark, and
                // Clear Recent has never touched those (a design open now, or a linked file, keeps
                // its access).
                let cleared = std::mem::take(&mut app.home.recent);
                app.home.forgotten.extend(cleared);
                app.home.opened_at.clear();
            }
            Self::Settings => crate::prefs::open_at(app, 0),
            Self::Shortcuts => {
                app.keymap.open = true;
            }
            Self::AgentChat => crate::agent_chat::toggle(app),
            Self::Quit => crate::documents::request_quit(app),
        }
    }
}

/// New Drawing: enter Drawing first, then make the drawing, so it opens on its first sheet. A
/// drawing open in Design would refuse every model command, so a refused create goes back, but
/// only if this call entered Drawing: started in Drawing, the user stays where they were.
fn new_drawing(app: &mut SolveApp) {
    let entered = !crate::drawing_workspace::active(app);
    let made = crate::workspace::enter(app, "drawing").and_then(|()| {
        let params = crate::prefs::drawing_started_in_app(app, json!({}));
        app.run("drawing.create", params).map(drop).inspect_err(|_| {
            if entered {
                let _ = crate::workspace::enter(app, "design");
            }
        })
    });
    if let Err(error) = made {
        app.set_status(error, true);
    }
}

fn file_menu(app: &mut SolveApp, ctx: &egui::Context) {
    let id = egui::Id::unique("sc_file_menu");
    if !ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    let rows = file_rows(app);
    let at = pos2(ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("sc_file_menu_x"))).unwrap_or(100.0), APP_BAR_HEIGHT);
    let just_opened = ctx.data(|d| d.get_temp::<u64>(egui::Id::unique("sc_file_menu_opened"))) == Some(ctx.cumulative_pass_nr());
    let anchor = ctx
        .data(|data| data.get_temp::<Rect>(egui::Id::unique("sc_file_menu_anchor")))
        .filter(|rect| rect.is_finite() && rect.is_positive())
        .map_or(crate::ui_kit::MenuAnchor::Point(at), crate::ui_kit::MenuAnchor::Rect);
    let out = crate::ui_kit::Menu::popup(ctx, egui::Id::unique("sc_file_area"), anchor, &rows, just_opened);
    if let Some(chosen) = out.picked {
        run_file_row(app, &chosen.id);
    }
    if out.close {
        ctx.data_mut(|d| d.insert_temp(id, false));
    }
}

/// The File menu's rows, each named by what it runs ([`run_file_row`]).
pub(crate) fn file_rows(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let row = |id: &str, label: &str, key: &str, icon: &str, enabled: bool| Item::action(id, label, icon).key(key).on_if(enabled);
    let button = |id: &str, label: &str, icon: &str, tip: Option<&str>| {
        let mut item = Item::action(id, label, icon);
        item.tip = tip.map(str::to_string);
        item
    };
    // Home hides the document. Actions that need it are disabled there.
    let shown = design_shown(app);
    let open_drawing = crate::drawing_workspace::active(app) && app.session.open_drawing.is_some();
    // The rows name their keys as the platform names them (Cmd on macOS), like every other menu.
    let (new_key, open_key, save_key) =
        (crate::ui_kit::chord_label("Ctrl+N"), crate::ui_kit::chord_label("Ctrl+O"), crate::ui_kit::chord_label("Ctrl+S"));
    let mut rows = vec![row("new", tr!(app, "ui.new_design"), &new_key, "new", true)];
    // The icon `drawing.create` itself uses.
    rows.push(row("new_drawing", tr!(app, "ui.new_drawing"), "", "new", FileAction::NewDrawing.enabled(app)));
    // Linked design: parts, assemblies and drawings in files of their own.
    rows.push(row("new_part", tr!(app, "ui.new_part"), "", "new", FileAction::NewPart.enabled(app)));
    rows.push(row("new_assembly", tr!(app, "ui.new_assembly"), "", "new", FileAction::NewAssembly.enabled(app)));
    rows.push(row("new_drawing_file", &format!("{}…", tr!(app, "ui.new_drawing_file")), "", "new", FileAction::NewDrawingFile.enabled(app)));
    rows.push(row("open", &format!("{}…", tr!(app, "ui.open")), &open_key, "open", true));
    let mut recent: Vec<Item> = app
        .home
        .recent
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let missing = if crate::home::available(app, path) { "" } else { " (missing)" };
            let (label, full) = recent_row_text(path, missing);
            button(&format!("recent:{i}"), &label, "open", Some(&full))
        })
        .collect();
    recent.push(Item::sep());
    recent.push(button("clear_recent", tr!(app, "ui.clear_recent"), "delete", None));
    rows.push(Item::submenu("file.open_recent", tr!(app, "ui.open_recent"), "open", recent));
    if app.services.browser_files.is_some() {
        rows.push(row("browser_files", tr!(app, "file_menu.browser_files"), "", "open", true));
    }
    rows.push(Item::sep());
    rows.push(row("save", tr!(app, "ui.save"), &save_key, "save", shown));
    let key = |id: &str| crate::keymap::display_for(app, id).unwrap_or_default();
    rows.push(row("save_as", &format!("{}…", tr!(app, "ui.save_as")), &key("file.save_as"), "save", shown));
    rows.push(row("save_all", tr!(app, "cmd.file.save_all"), &key("file.save_all"), "save", shown));
    rows.push(row("revert", tr!(app, "ui.revert_to_saved"), "", "open", shown && app.session.path.is_some()));
    // Package writes a new file on disk; the browser build has no folder to write it in.
    if !cfg!(target_arch = "wasm32") {
        rows.push(row("package", &format!("{}…", tr!(app, "cmd.file.package")), "", "save", shown));
    }
    if app.services.download_design.is_some() {
        rows.push(row("download", app.tr_label("Download design"), "", "export", shown));
    }
    rows.push(Item::sep());
    let sub = |id: &str, label: &str, icon: &str, rows| Item::submenu(id, label, icon, rows);
    rows.push(sub(
        "file.menu.insert",
        tr!(app, "file_menu.insert"),
        "import",
        vec![
            row("component.insert_design", tr!(app, "file_menu.design"), "", "component", shown),
            row("file.insert_step", tr!(app, "file_menu.step"), &key("file.insert_step"), "import", shown),
            row("file.insert_mesh", tr!(app, "file_menu.mesh_file"), &key("file.insert_mesh"), "mesh_import", shown),
            row("pointcloud.insert", tr!(app, "file_menu.point_cloud"), &key("pointcloud.insert"), "import", shown),
        ],
    ));
    // Kept as last ticked; the menu stays open, so a format can be picked next.
    let visible_only = Item::action(EXPORT_VISIBLE_ONLY, tr!(app, "file_menu.visible_bodies_only"), "eye")
        .checked(app.preferences.export_visible_only)
        .keep_open(true)
        .on_if(shown);
    let mut cad = vec![row("file.export_step", tr!(app, "file_menu.step"), &key("file.export_step"), "export", shown)];
    // Keep STEP and its shortcut going straight to Save, even when the design has face groups or GD&T.
    cad.push(row("export_step_options", tr!(app, "file_menu.step_options"), "", "export", shown && FileAction::Export("step").enabled(app)));
    cad.push(row("export_iges", tr!(app, "file_menu.iges"), "", "export", shown));
    cad.push(row("export_iges_options", tr!(app, "file_menu.iges_options"), "", "export", shown && FileAction::Export("igs").enabled(app)));
    cad.push(row("file.export_view_dxf", tr!(app, "file_menu.view_dxf"), &key("file.export_view_dxf"), "export", shown));
    let mut exports = vec![
        visible_only,
        Item::sep(),
        sub("file.menu.cad_2d", tr!(app, "file_menu.cad_2d"), "export", cad),
        sub(
            "file.menu.mesh",
            tr!(app, "file_menu.mesh"),
            "mesh_export",
            vec![
                row("file.export_3mf", tr!(app, "file_menu.3mf"), &key("file.export_3mf"), "mesh_export", shown),
                row("file.export_stl", tr!(app, "file_menu.stl"), &key("file.export_stl"), "mesh_export", shown),
                row("file.export_obj", tr!(app, "file_menu.obj"), &key("file.export_obj"), "mesh_export", shown),
            ],
        ),
        sub(
            "file.menu.scene",
            tr!(app, "file_menu.scene"),
            "export",
            vec![
                row("export_glb", tr!(app, "file_menu.glb"), "", "export", shown),
                row("export_usd", tr!(app, "file_menu.openusd"), "", "export", shown),
            ],
        ),
        sub(
            "file.menu.simulation",
            tr!(app, "file_menu.simulation"),
            "export",
            vec![
                row("file.export_urdf", tr!(app, "file_menu.urdf"), &key("file.export_urdf"), "export", shown),
                row("file.export_mjcf", tr!(app, "file_menu.mjcf"), &key("file.export_mjcf"), "export", shown),
                row("file.export_sdf", tr!(app, "file_menu.sdf"), &key("file.export_sdf"), "export", shown),
            ],
        ),
        Item::sep(),
        row("export_scad", tr!(app, "file_menu.openscad"), "", "export", shown),
        row("export_json", tr!(app, "file_menu.design_json"), "", "export", shown),
    ];
    let plugin_exports = crate::plugin_slots::export_slots(app)
        .into_iter()
        .map(|(format, label)| row(&format!("{PLUGIN_EXPORT}{format}"), &label, "", "export", shown))
        .collect::<Vec<_>>();
    if !plugin_exports.is_empty() {
        exports.push(sub("file.menu.additional_formats", tr!(app, "file_menu.additional_formats"), "export", plugin_exports));
    }
    if open_drawing {
        rows.push(row("drawing.export", &format!("{}…", tr!(app, "ui.drawing_export.title")), &key("drawing.export"), "export", shown));
    }
    rows.push(sub("file.menu.export", tr!(app, "file_menu.export"), "export", exports));
    rows.push(row(
        "file.send_to_slicer",
        tr!(app, "cmd.file_send_to_slicer"),
        &key("file.send_to_slicer"),
        "mesh_export",
        shown && crate::dialogs_save_mesh::available(app),
    ));
    // Print stays directly accessible when a drawing is open.
    if open_drawing {
        rows.push(row("drawing.print", &format!("{}…", tr!(app, "ui.drawing_print.menu")), &key("drawing.print"), "export", true));
    }
    rows.push(Item::sep());
    rows.push(row("document.metadata", &format!("{}…", app.tr_label("Design Properties")), "", "settings", shown));
    // The open drawing's own settings, beside the design's: only while a drawing is open in Drawing.
    if crate::drawing_workspace::drawing_settings::available(app) {
        let id = crate::drawing_workspace::drawing_settings::COMMAND;
        rows.push(row(id, &format!("{}…", tr!(app, "cmd.drawing_set")), "", "settings", shown));
    }
    rows.push(row("file.verify", tr!(app, "cmd.file.verify"), &key("file.verify"), "shield", shown && app.session.path.is_some()));
    rows.push(Item::sep());
    let mut settings = vec![
        row("settings", &format!("{}…", tr!(app, "ui.preferences")), "", "settings", true),
        row("shortcuts", &format!("{}…", tr!(app, "ui.keyboard_shortcuts")), "", "list", true),
        row("ui.appBarCustomize", app.tr_by_id("cmd.ui.appBarCustomize"), "", "settings", true),
    ];
    if !cfg!(target_arch = "wasm32") {
        settings.push(row("plugins.preferences", &format!("{}…", tr!(app, "ui.plugins")), "", "prefs_plugins", true));
    }
    rows.push(sub("file.menu.settings", tr!(app, "file_menu.settings"), "settings", settings));
    let entries = crate::plugin_slots::items(app, crate::plugin_slots::Slot::Menu("File"));
    if !entries.is_empty() {
        rows.push(Item::sep());
    }
    for item in entries {
        rows.push(row(&item.command, &item.label, "", &item.icon, shown || item.importer));
    }
    rows.push(Item::sep());
    if crate::install::offered(app).is_some() {
        rows.push(button("install", tr!("install.menu"), "new", Some(tr!("install.button_tip"))));
    }
    rows.push(row("quit", tr!(app, "ui.quit"), "", "close", true));
    rows
}

/// An Open Recent row's label and hover text: the file name first, so a long folder can't cut it
/// off, then its folder; the hover says the whole path.
fn recent_row_text(path: &str, note: &str) -> (String, String) {
    let full = crate::display_user_path(path);
    let file = std::path::Path::new(full);
    let label = match (file.file_name(), file.parent().filter(|folder| !folder.as_os_str().is_empty())) {
        (Some(name), Some(folder)) => {
            format!("{}{note} — {}", name.to_string_lossy(), crate::home::friendly_path(&folder.to_string_lossy()))
        }
        _ => format!("{full}{note}"),
    };
    (label, full.to_string())
}

/// The File menu row that starts command `id` the way the menu does (a picker for the file), for
/// commands that need a path or a format and so can't start with no values. Command search starts
/// these through the menu (#9734).
pub(crate) fn file_menu_row(id: &str) -> Option<&'static str> {
    Some(match id {
        "file.export_stl" => "file.export_stl",
        "file.export_3mf" => "file.export_3mf",
        "file.export_step" => "file.export_step",
        "file.export_obj" => "file.export_obj",
        "file.export_urdf" => "file.export_urdf",
        "file.save_as" => "save_as",
        "file.package" => "package",
        "doc.open" => "open",
        _ => return None,
    })
}

/// The File › Export row that ticks Visible bodies only ([`SolveApp::preferences`]'s
/// `export_visible_only`, #26619).
pub(crate) const EXPORT_VISIBLE_ONLY: &str = "export_visible_only";

/// The File menu row of an export slot: this, then its `plugin_id.entry`.
const PLUGIN_EXPORT: &str = "plugin_export:";

/// Runs the File menu's row `id` ([`file_rows`]).
pub(crate) fn run_file_row(app: &mut SolveApp, id: &str) {
    if id == "plugins.preferences" {
        crate::prefs::open_at(app, crate::prefs::PAGE_PLUGINS);
        return;
    }
    if crate::plugin_slots::items(app, crate::plugin_slots::Slot::Menu("File")).iter().any(|item| item.command == id) {
        crate::plugin_slots::begin(app, id);
        return;
    }
    // An export slot opens its dialog: the options, then where to save.
    if let Some(format) = id.strip_prefix(PLUGIN_EXPORT) {
        crate::plugin_slots::begin(app, format);
        return;
    }
    if let Some(i) = id.strip_prefix("recent:").and_then(|i| i.parse::<usize>().ok()) {
        if let Some(path) = app.home.recent.get(i).cloned() {
            FileAction::OpenRecent(path).run(app);
        }
        return;
    }
    match id {
        "ui.appBarCustomize" => app.start(id),
        "new" => FileAction::New.run(app),
        "new_drawing" => FileAction::NewDrawing.run(app),
        "new_part" => FileAction::NewPart.run(app),
        "new_assembly" => FileAction::NewAssembly.run(app),
        "new_drawing_file" => FileAction::NewDrawingFile.run(app),
        "open" => FileAction::Open.run(app),
        "clear_recent" => FileAction::ClearRecent.run(app),
        "file.insert_step" => FileAction::Command("file.insert_step").run(app),
        "file.insert_mesh" => FileAction::Command("file.insert_mesh").run(app),
        "component.insert_design" => FileAction::Command("component.insert_design").run(app),
        "file.export_stl" => FileAction::Command("file.export_stl").run(app),
        "file.export_3mf" => FileAction::Command("file.export_3mf").run(app),
        "file.export_step" => FileAction::Command("file.export_step").run(app),
        "file.export_view_dxf" => FileAction::Command("file.export_view_dxf").run(app),
        "file.export_obj" => FileAction::Command("file.export_obj").run(app),
        "file.export_urdf" => FileAction::Command("file.export_urdf").run(app),
        "file.export_mjcf" => FileAction::Command("file.export_mjcf").run(app),
        "file.export_sdf" => FileAction::Command("file.export_sdf").run(app),
        "document.metadata" => FileAction::Command("document.metadata").run(app),
        "drawing.export" | "drawing.print" => app.start(id),
        "drawing.set" => FileAction::Command("drawing.set").run(app),
        "pointcloud.insert" | "file.send_to_slicer" | "file.send_to_app" => app.start(id),
        "save" => FileAction::Save.run(app),
        "save_as" => FileAction::SaveAs.run(app),
        "package" => crate::dialogs_package::open(app),
        "save_all" => FileAction::SaveAll.run(app),
        "revert" => FileAction::Revert.run(app),
        "save_json" => FileAction::SaveJson.run(app),
        "file.verify" => FileAction::VerifySignature.run(app),
        "download" => download_design(app),
        "browser_files" => {
            if let Some(show) = &app.services.browser_files {
                show();
            }
        }
        "export_step_options" => {
            let pmi = step_pmi_default(app);
            export_options(app, "step", crate::dialogs::Kind::StepExport { named_selections: false, pmi, edition: 0, unit: 0, sketch_curves: false });
        }
        "export_iges_options" => export_options(app, "igs", crate::dialogs::Kind::IgesExport { sketch_curves: false }),
        "export_iges" => FileAction::Export("igs").run(app),
        "export_glb" => FileAction::Export("glb").run(app),
        "export_scad" => FileAction::Export("scad").run(app),
        "export_usd" => FileAction::Export("usd").run(app),
        "export_json" => FileAction::Export("json").run(app),
        EXPORT_VISIBLE_ONLY => app.preferences.export_visible_only = !app.preferences.export_visible_only,
        "install" => {
            if let Some(offer) = crate::install::offered(app) {
                crate::install::start(app, offer);
            }
        }
        "settings" => FileAction::Settings.run(app),
        "shortcuts" => FileAction::Shortcuts.run(app),
        "quit" => FileAction::Quit.run(app),
        _ => {}
    }
}

/// The Drawing tool `key` starts on a drawing's sheet (`on_sheet`): the one that does there what
/// the sketch tool bound to the key does in a sketch. None while a sheet sketch is being edited,
/// where the key is the sketch's own.
fn sheet_tool(app: &SolveApp, on_sheet: bool, key: &str) -> Option<&'static str> {
    if !on_sheet || app.session.active_sketch.is_some() {
        return None;
    }
    crate::keymap::commands_for(app, key).into_iter().find_map(crate::drawing_workspace::counterpart)
}

/// Whether a drawing's sheet has something to do for `key`, and `id`, the command it runs.
pub(crate) fn on_sheet(app: &SolveApp, id: &str, key: &str) -> bool {
    sheet_tool(app, true, key).is_some() || matches!(id, "select.all" | "edit.undo" | "edit.redo") || crate::drawing_workspace::runs_on_sheet(id)
}

/// Whether `key` begins a two-key shortcut that works here: over the model (`shown`), or on a
/// drawing's sheet (`sheet`), where only what the sheet has runs. A key that starts a tool of the
/// sheet by itself does so at once.
fn begins_two_keys(app: &SolveApp, shown: bool, sheet: bool, key: &str) -> bool {
    (shown || sheet) && sheet_tool(app, sheet, key).is_none() && !crate::keymap::begun_by(app, key).is_empty()
}

/// Runs the two-key shortcut `both`. False where it is no command's, or only a model command's
/// while a drawing's sheet has the keys.
pub(crate) fn run_two_keys(app: &mut SolveApp, shown: bool, sheet: bool, both: &str) -> bool {
    if !(shown || sheet) || crate::keymap::commands_for(app, both).is_empty() {
        return false;
    }
    if let Some(tool) = sheet_tool(app, sheet, both) {
        app.start(tool);
        return true;
    }
    match crate::keymap::command_for(app, both) {
        Some("edit.undo") if crate::tools::undo_spline_point(app) => {}
        Some(id @ ("edit.undo" | "edit.redo")) => app.undo_or_redo(id),
        Some(id) if !shown && !on_sheet(app, id, both) => return false,
        // A key alone rolls the view in `navigation::view_key`, which never sees two.
        Some(id) if crate::navigation::rolls_view(id).is_some() => {
            if !crate::render_workspace::result_active(app) {
                app.start(id);
            }
        }
        None if !shown => return false,
        _ => crate::keymap::press(app, both, false),
    }
    true
}

/// Whether an open drawing takes the keys (its selection keys and its own history), not the design
/// behind it.
pub(crate) fn drawing_keys(app: &SolveApp) -> bool {
    crate::drawing_workspace::active(app) && app.bom.is_none() && app.design_properties.is_none() && !crate::dialogs_sheet::flat_active(app)
}

/// Whether Cut, Copy and Paste act on the design: it is on screen and no drawing takes the keys.
pub fn design_clipboard(app: &SolveApp) -> bool {
    design_shown(app) && !drawing_keys(app)
}

/// Whether the design is on screen: viewport/menu editing stays disabled behind File.
/// File owns its explicit Save/Save As/export actions and returns to the design before dispatch.
pub fn design_shown(app: &SolveApp) -> bool {
    !app.home.open
}

/// App-bar clicks use committed history, even while a dialog has its own pick history.
/// Drawing and Forms descriptions remain separate; their buttons keep the existing tooltip.
fn model_history_tip(app: &SolveApp, steps: &[solidcraft_engine::Snapshot], base: String, shown: bool) -> String {
    let part = app.session.history_part();
    if !shown || part.is_some() || app.session.forms_prototype.is_some() {
        return base;
    }
    let Some(step) = steps.iter().rev().find(|step| step.part == part).filter(|step| !step.label.trim().is_empty()) else {
        return base;
    };
    // History retains source labels, including names of grouped commands, rather than command IDs.
    tr!(app, "ui.model_history_tip", command = &base, action = app.tr_label(&step.label))
}

/// The parameters a save takes from Preferences. Signing is off by default; a signing key left
/// empty asks GnuPG for its default key.
pub(crate) fn provenance_params(app: &SolveApp) -> Value {
    let mut params = json!({});
    if app.preferences.sign_saved_designs {
        params["sign"] = json!(true);
        let key = app.preferences.signing_key.trim();
        if !key.is_empty() {
            params["signing_key"] = json!(key);
        }
    }
    params
}

pub fn save(app: &mut SolveApp) {
    if crate::weld_wait::save_behind(app, crate::weld_wait::SAVE, Value::Null) {
        return;
    }
    if app.session.forms_prototype.is_some() {
        app.set_status(tr!(app, "forms.prototype.finish_before_save").to_owned(), true);
        return;
    }
    if crate::save_job::host_pending(app, app.session.uid) {
        if !crate::documents::saving_to_close(app) {
            app.set_status(tr!(app, "ui.browser_save_in_progress"), true);
        }
        return;
    }
    if crate::browser::asks_capture(app, crate::browser::SAVE) {
        app.tree.capture_prompt = Some(crate::browser::SAVE.into());
        return;
    }
    if app.disk_prompt {
        return;
    }
    // A file that is writable again is saved to, with no question.
    crate::open_elsewhere::recheck_shown(app);
    if app.session.path.is_none() {
        save_as(app);
    } else if app.session.read_only {
        app.set_status(tr!("document.read_only_save"), false);
        save_copy(app);
    } else {
        crate::save_job::start(app, "file.save", provenance_params(app));
    }
}

/// Save every open tab that is dirty and already has a writable file path.
pub fn save_all(app: &mut SolveApp) {
    if crate::weld_wait::save_all_behind(app) {
        return;
    }
    crate::save_job::start_all(app);
}

pub(crate) fn save_as(app: &mut SolveApp) {
    // Drawing shows a drawing kept in a drawing file of its own: Save As writes that file anew.
    if crate::drawing_workspace::active(app)
        && let Some(id) = app.session.open_drawing
        && let Some(file) = app.session.drawing_files.get(&id).cloned()
    {
        save_drawing_file_as(app, id, &file);
        return;
    }
    save_as_with_extension(app, own_design_extension(app));
}

/// The extension Save As offers: the open file's own when it is one a design is saved as today
/// (`.sc`, `.scprt` or `.scasm`, which hold the same design), a new part's or assembly's
/// (`Session::save_extension`), else `.sc`.
fn own_design_extension(app: &SolveApp) -> &'static str {
    let own = app.session.path.as_deref().and_then(|path| std::path::Path::new(path).extension()).and_then(|e| e.to_str());
    let fresh = if app.session.path.is_none() { app.session.save_extension } else { None };
    solidcraft_engine::io::SAVED_DESIGN_EXTS
        .iter()
        .copied()
        .find(|ext| own.or(fresh).is_some_and(|own| own.eq_ignore_ascii_case(ext)))
        .unwrap_or(solidcraft_engine::io::DESIGN_EXT)
}

/// Save As for a drawing kept in the drawing file `file`: a new `.scdwg` the drawing is kept in
/// from then on (`drawing.save_file`); the design and the old file stay as they are.
fn save_drawing_file_as(app: &mut SolveApp, id: u64, file: &str) {
    let stem = std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| app.session.save_as_name());
    let name = format!("{stem}.{}", solidcraft_engine::io::DRAWING_EXT);
    app.pick_save(&name, &[solidcraft_engine::io::DRAWING_EXT], move |app, path| {
        let Some(path) = path else { return };
        let params = json!({"path": path, "drawing": solidcraft_engine::doc::ids::encode(id)});
        match app.run("drawing.save_file", params) {
            Ok(saved) => {
                let written = saved["path"].as_str().unwrap_or(&path).to_string();
                crate::save_job::save_as_ended(app, &written, None);
                app.home.add_recent(&written);
                let name = std::path::Path::new(&written).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(written);
                app.set_localized_status(tr!(app, "drawing.file_saved", name = &name), false);
            }
            Err(error) => match crate::save_job::save_as_ended(app, &path, Some(&error)) {
                Some(folder) => crate::save_job::say_try_folder(app, &error, &folder),
                None => app.set_status(error, true),
            },
        }
    });
}

/// Save As offering a copy's name ("Bracket copy"), so the file it is a copy of is kept.
pub(crate) fn save_copy(app: &mut SolveApp) {
    let name = tr!("document.copy_name", name = &app.session.save_as_name());
    save_as_named(app, &name, own_design_extension(app));
}

/// Save As offers the open file's own name, not the name stored in the design (#8329).
fn save_as_with_extension(app: &mut SolveApp, extension: &str) {
    let name = app.session.save_as_name();
    save_as_named(app, &name, extension);
}

pub(crate) fn save_as_named(app: &mut SolveApp, name: &str, extension: &str) {
    if crate::weld_wait::save_behind(app, crate::weld_wait::SAVE_AS, json!([name, extension])) {
        return;
    }
    if app.session.forms_prototype.is_some() {
        app.set_status(tr!(app, "forms.prototype.finish_before_save").to_owned(), true);
        return;
    }
    if crate::save_job::host_pending(app, app.session.uid) {
        app.set_status(tr!(app, "ui.browser_save_in_progress"), true);
        return;
    }
    // The Capture Position question first, as Save asks it: the file can't hold a move not
    // captured yet (#9736).
    if crate::browser::asks_capture(app, crate::browser::SAVE) {
        app.tree.capture_prompt = Some(crate::browser::save_as_question(name, extension));
        return;
    }
    let name = format!("{name}.{extension}");
    app.pick_save(&name, &solidcraft_engine::io::formats::DESIGN_SAVE_EXTS, |app, path| {
        // A save under way answers a closing tab when it ends.
        if let Some(path) = path
            && {
                let mut params = provenance_params(app);
                // A JSON design has no container to sign; asking would make this save fail.
                if std::path::Path::new(&path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                    && let Some(params) = params.as_object_mut()
                {
                    params.remove("sign");
                    params.remove("signing_key");
                }
                params["path"] = json!(path);
                crate::save_job::start(app, "file.save_as", params)
            }
        {
            return;
        }
        crate::documents::saved_for_close(app);
    });
}

/// File > Download design (browser build): the open design as a `.sc` file download.
pub(crate) fn download_design(app: &mut SolveApp) {
    if app.session.forms_prototype.is_some() {
        app.set_status(tr!(app, "forms.prototype.finish_before_save").to_owned(), true);
        return;
    }
    if crate::browser::asks_capture(app, crate::browser::SAVE) {
        app.tree.capture_prompt = Some(crate::browser::DOWNLOAD.into());
        return;
    }
    let name = format!("{}.{}", app.session.doc.name, solidcraft_engine::io::DESIGN_EXT);
    let result = app
        .session
        .design_container(solidcraft_engine::io::DesignCompression::Fast, false, false)
        .map_err(|e| e.to_string())
        .and_then(|bytes| app.services.download_design.as_ref().map_or(Ok(()), |download| download(&name, &bytes)));
    match result {
        Ok(()) => app.set_localized_status(tr!(app, "file.downloaded", name = &name), false),
        Err(e) => app.set_localized_status(tr!(app, "file.download_failed", error = &crate::i18n::tr_diagnostic(&e)), true),
    }
}

pub(crate) fn export(app: &mut SolveApp, ext: &str) {
    // These formats write bodies, and `file.export` refuses them without one: say so before
    // asking for options or a file, in its words. Not SDF: it writes the links and joints too,
    // as URDF and MJCF do, so a design without bodies has something to export.
    if matches!(ext, "step" | "igs" | "obj" | "glb" | "usd" | "3dm") && app.session.model.state().bodies.is_empty() {
        app.set_status("nothing to export: the design has no bodies", true);
        return;
    }
    match ext {
        // MJCF is saved as the usual `.xml`, which alone does not name the format.
        "mjcf" => export_as(app, "xml", Some("mjcf")),
        // SDF asks whether gravity pulls on the links first, then for the model's folder
        // (`dialogs_sdf`). The model is the assembly as a simulator moves it: a link per placement
        // and the joints between them (`kinematics`), every copy of a sub-assembly with its own.
        "sdf" => crate::dialogs_sdf::open(app),
        _ => export_as(app, ext, None),
    }
}

/// Each format's own export command, started from its key, command search or the File menu,
/// does what that File › Export item does: STEP, OBJ and URDF ask where to save, STL and 3MF
/// open the mesh dialog with the format chosen. `false`: `id` is no such command.
pub(crate) fn start_export(app: &mut SolveApp, id: &str) -> bool {
    if id == "file.export_urdf_options" {
        if FileAction::Export("urdf").enabled(app) {
            crate::dialogs_urdf::open(app);
        }
        return true;
    }
    let (extension, mesh) = match id {
        "file.export_step" => ("step", false),
        "file.export_obj" => ("obj", false),
        "file.export_urdf" => ("urdf", false),
        "file.export_mjcf" => ("mjcf", false),
        "file.export_sdf" => ("sdf", false),
        "file.export_stl" => ("stl", true),
        "file.export_3mf" => ("3mf", true),
        _ => return false,
    };
    // As the File menu's items: not while a file is being picked or loaded, or behind a bug report.
    if !FileAction::Export(extension).enabled(app) {
        return true;
    }
    if mesh {
        crate::dialogs_save_mesh::start_with_format(app, extension);
    } else {
        export(app, extension);
    }
    true
}

/// `file.export`'s `writer` for a file `name` (a path or a format): cadmpeg's for a STEP or IGES
/// file while Preferences › General › Export STEP and IGES with cadmpeg is on; else left out, so
/// SolidCraft's own writer writes it. The command never reads the preference itself.
pub(crate) fn with_export_writer(app: &SolveApp, name: &str, params: &mut Value) {
    let step_or_iges = solidcraft_engine::io::Format::from_name(name).is_ok_and(|f| f.takes("writer"));
    if app.preferences.cadmpeg_export && step_or_iges {
        params["writer"] = json!("cadmpeg");
    }
}

fn export_filename(app: &SolveApp, ext: &str) -> String {
    let body = crate::export_name::first_body(app);
    format!("{}.{ext}", crate::export_name::offered(app, body.as_deref(), &app.session.doc.name))
}

/// Whether a STEP file's GD&T and dimensions are written, and read in, unless the person says
/// otherwise: where the STEP options' and the import options' tick starts, and what an export or an
/// import that shows no options does.
pub(crate) const STEP_PMI_BY_DEFAULT: bool = false;

/// Whether the shown design's STEP export starts with its GD&T and dimensions included.
fn step_pmi_default(app: &SolveApp) -> bool {
    STEP_PMI_BY_DEFAULT && app.session.doc.has_pmi()
}

/// The AP242 editions STEP options offers, in its order: the first is what every other export writes.
const STEP_EDITIONS: [u8; 4] = [1, 2, 3, 4];

/// What STEP options asks of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StepOptions {
    named_selections: bool,
    pmi: bool,
    /// An index into [`STEP_EDITIONS`].
    edition: usize,
    /// An index into `LengthUnit::ALL`.
    unit: usize,
    /// File › Export › Visible bodies only (#26619).
    visible_only: bool,
    instance_suffix: bool,
    sketch_curves: bool,
}

impl StepOptions {
    /// The dialog's choices with the preferences every STEP export follows.
    pub(crate) fn of(app: &SolveApp, named_selections: bool, pmi: bool, edition: usize, unit: usize, sketch_curves: bool) -> Self {
        let (visible_only, instance_suffix) = (app.preferences.export_visible_only, app.preferences.step_export_instance_suffix);
        Self { named_selections, pmi, edition, unit, visible_only, instance_suffix, sketch_curves }
    }

    /// `file.export_step`'s parameters for the design of `session`, without the path.
    pub(crate) fn params(self, session: &solidcraft_engine::Session) -> Value {
        let mut params = json!({"instance_suffix": self.instance_suffix});
        if let Some(edition) = STEP_EDITIONS.get(self.edition).filter(|_| self.edition > 0) {
            params["ap242_edition"] = json!(edition);
        }
        if let Some(unit) = solidcraft_kernel::LengthUnit::ALL.get(self.unit).filter(|_| self.unit > 0) {
            params["units"] = json!(unit.symbol());
        }
        if self.sketch_curves {
            params["sketch_curves"] = json!(true);
        }
        if self.named_selections {
            params["named_selections"] = json!(true);
        }
        if self.pmi {
            params["pmi"] = json!(true);
            // A flat file of a design with components names the placed bodies it holds.
            if !self.named_selections && !self.visible_only && !session.doc.occurrences.is_empty() {
                let world = crate::open_meshing::session_world(session);
                params["bodies"] = json!(world.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>());
            }
        }
        // Named faces on hidden bodies are left out with their bodies.
        if self.visible_only {
            params["visible_only"] = json!(true);
        }
        params
    }
}

/// Opens the options dialog `kind` of an export with extension `ext`, unless a file operation is in
/// progress.
fn export_options(app: &mut SolveApp, ext: &'static str, kind: crate::dialogs::Kind) {
    if !FileAction::Export(ext).enabled(app) {
        return;
    }
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    app.dialog = Some(crate::dialogs::Dialog::new(kind, Vec::new()));
}

/// Only SolidCraft's STEP writer supports named faces and GD&T, both in a flat file, a later
/// AP242 `edition` (an index into [`STEP_EDITIONS`]), another length `unit` (an index into
/// `LengthUnit::ALL`, millimetres first) and the curves of sketches. Leave the user's usual writer
/// and assembly structure alone when the options are as they start.
pub(crate) fn export_step(app: &mut SolveApp, named_selections: bool, pmi: bool, edition: usize, unit: usize, sketch_curves: bool) {
    if !named_selections && !pmi && edition == 0 && unit == 0 && !sketch_curves {
        return export_as(app, "step", None);
    }
    let name = export_filename(app, "step");
    app.pick_save(&name, &["step"], move |app, path| {
        if let Some(path) = path {
            let params = StepOptions::of(app, named_selections, pmi, edition, unit, sketch_curves).params(&app.session);
            crate::file_load::export_command(app, &path, "file.export_step", params, true, crate::file_load::ExportReport::File);
        }
    });
}

/// Export to an IGES file, with the curves of the visible sketches when `sketch_curves` is set:
/// SolidCraft's own writer writes those, so the user's usual writer is left aside then.
pub(crate) fn export_iges(app: &mut SolveApp, sketch_curves: bool) {
    export_with(app, "igs", None, sketch_curves);
}

/// Export the curves of the sketch `id` alone, as STEP or IGES by the extension chosen.
pub(crate) fn export_sketch(app: &mut SolveApp, id: u64) {
    let name = app.session.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    app.pick_save(&format!("{name}.step"), &["step", "igs"], move |app, path| {
        if let Some(path) = path {
            let params = json!({"path": path, "sketch_curves": [id], "sketch_curves_only": true});
            crate::file_load::export(app, &path, params, true);
        }
    });
}

/// Export to a file with extension `ext`, in `format` when the extension alone doesn't name it.
fn export_as(app: &mut SolveApp, ext: &str, format: Option<&str>) {
    export_with(app, ext, format, false);
}

/// [`export_as`], with the curves of the visible sketches when `sketch_curves` is set.
fn export_with(app: &mut SolveApp, ext: &str, format: Option<&str>, sketch_curves: bool) {
    let name = export_filename(app, ext);
    let format = format.map(str::to_string);
    // OpenUSD: the extension chosen picks binary (`.usd`, `.usdc`), text (`.usda`) or a package
    // (`.usdz`).
    let exts: &[&str] = if solidcraft_engine::io::is_usd_path(&name) { &solidcraft_engine::io::USD_EXTS } else { std::slice::from_ref(&ext) };
    app.pick_save(&name, exts, move |app, path| {
        let Some(path) = path else { return };
        let mut params = json!({"path": path});
        if let Some(format) = &format {
            params["format"] = json!(format);
        }
        if sketch_curves {
            params["sketch_curves"] = json!(true);
        } else {
            with_export_writer(app, format.as_deref().unwrap_or(&path), &mut params);
        }
        // GLB only, and not read for the other formats.
        params["hierarchy"] = json!(app.preferences.glb_export_hierarchy);
        // STEP only, and not read for the other formats (#31153).
        params["instance_suffix"] = json!(app.preferences.step_export_instance_suffix);
        if app.preferences.export_visible_only && takes_visible_only(format.as_deref().unwrap_or(&path)) {
            params["visible_only"] = json!(true);
        }
        // Written on the file worker. A refused export says why on the status line (`run`
        // reports nothing by itself).
        crate::file_load::export(app, &path, params, true);
    });
}

/// Whether File › Export's Visible bodies only applies to a file `name` (a path or a format): every
/// format `file.export` writes bodies of, not URDF, MJCF, SDF and design JSON, which write the
/// whole design and refuse `visible_only`.
fn takes_visible_only(name: &str) -> bool {
    use solidcraft_engine::io::Format;
    Format::from_name(name).is_ok_and(|format| format.takes("visible_only"))
}

/// The status line after an export: where the file went, with the bodies the exporter skipped and
/// the first warning its writer gave. Each warning is kept in Messages, so what the file leaves out
/// stays readable after the chip fades. For an export of the design shown.
pub(crate) fn exported(app: &mut SolveApp, path: &str, result: &Value, visible_only: bool) {
    let has_pmi = app.session.doc.has_pmi();
    exported_design(app, path, result, visible_only, has_pmi);
}

/// [`exported`] for a design that may not be the one shown any more; `has_pmi`: it has GD&T or
/// dimensions, so a STEP file without them says so.
pub(crate) fn exported_design(app: &mut SolveApp, path: &str, result: &Value, visible_only: bool, has_pmi: bool) {
    use crate::i18n::LocaleNames as _;

    let listed = |key: &str| -> Vec<String> {
        result.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    };
    // (a list of a component's welds says which are in no component there)
    let warnings = [listed("warnings"), listed("param_warnings")].concat();
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let warnings: Vec<String> = warnings.iter().map(|told| crate::dialogs_weld::in_words_of(told, language)).collect();
    for warning in &warnings {
        let text = language.diagnostic(warning);
        app.messages.push(&text, false, crate::now_ms());
    }
    let shown = crate::display_user_path(path);
    let mut line = if let Some(first) = warnings.first() {
        tr!(language, "ui.exported_with_warnings", path = &shown, count = &warnings.len().to_string(), warning = &language.diagnostic(first))
    } else {
        format!("Exported {shown}")
    };
    let skipped = listed("skipped");
    if !skipped.is_empty() {
        line.push_str(&tr!(language, "ui.exported_skipped", items = &skipped.join(", ")));
    }
    // The tick is kept from one export to the next: say it was on, so a forgotten tick is seen.
    if visible_only {
        line.push_str(tr!(language, "ui.exported_visible_only"));
    }
    // What of the GD&T the file holds, and each item it leaves out in Messages.
    if let Some(pmi) = result.get("pmi") {
        let count = |key: &str| pmi.get(key).and_then(Value::as_u64).unwrap_or(0).to_string();
        let (datums, tolerances, dimensions) = (count("datums"), count("tolerances"), count("dimensions"));
        line.push_str(" · ");
        line.push_str(&tr!(language, "ui.exported_pmi", datums = &datums, tolerances = &tolerances, dimensions = &dimensions));
        say_pmi_left_out(app, language, pmi.get("not_written"), &mut line, "ui.pmi_not_written");
    } else if solidcraft_engine::io::is_step_path(path) && has_pmi {
        // Written without it: say so, so nobody sends the file on thinking it is there.
        line.push_str(" · ");
        line.push_str(tr!(language, "ui.exported_without_pmi"));
    }
    app.set_localized_status(line, false);
}

/// The items of a STEP file's GD&T that were not written, or not read: each with its reason in
/// Messages, and how many on the status line `line`.
fn say_pmi_left_out(app: &mut SolveApp, language: solidcraft_ui_text::Locale, items: Option<&Value>, line: &mut String, item: &str) {
    use crate::i18n::LocaleNames as _;

    let items: Vec<&str> = items.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    for text in &items {
        app.messages.push(&language.format(item, &[("item", &language.diagnostic(text))]), false, crate::now_ms());
    }
    if !items.is_empty() {
        line.push(' ');
        line.push_str(&tr!(language, "ui.pmi_left_out", count = &items.len().to_string()));
    }
}

/// After a STEP file is opened or inserted with its GD&T: what came in on the status line, and each
/// item that did not in Messages. `joins`: the status line is about this file, and keeps its text,
/// its error and what it offers (Undo) with the counts added.
pub(crate) fn say_pmi_read(app: &mut SolveApp, reply: &Value, joins: bool) {
    let Some(pmi) = reply.get("pmi").filter(|pmi| pmi.is_object()) else { return };
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let count = |key: &str| pmi.get(key).and_then(Value::as_u64).unwrap_or(0).to_string();
    let mut line = tr!(language, "ui.imported_pmi", datums = &count("datums"), tolerances = &count("tolerances"));
    say_pmi_left_out(app, language, pmi.get("not_read"), &mut line, "ui.pmi_not_read");
    match app.status.as_mut().filter(|_| joins) {
        Some((text, ..)) => {
            text.push_str(" · ");
            text.push_str(&line);
            app.messages.push(&line, false, crate::now_ms());
        }
        None => app.set_localized_status(line, false),
    }
}

fn persistent_available(app: &SolveApp, id: &str) -> bool {
    state::persistent_available(id, app.preferences.viewport_section_status)
}

pub(crate) fn persistent_pressed(app: &SolveApp, id: &str) -> bool {
    app.preferences.persistent_ribbon_pressed
        && persistent_available(app, id)
        && command_state(&app.session, &StateOverlay::default(), id).checked == Some(true)
}

/// The text a ribbon button's width is measured from. A command's is its own label, as the
/// button draws it ([`SolveApp::tr_command`]), so a translation wider than another entry's
/// with the same English text is not cut short; a sketch family's is its family label,
/// whichever of its commands the button shows.
fn ribbon_size_label(
    app: &SolveApp,
    c: &'static solidcraft_engine::CommandSpec,
    family: Option<&'static crate::sketch_families::Family>,
) -> &'static str {
    match family {
        Some(family) => app.tr_label(crate::workspace::ribbon_family_label(family)),
        None => app.tr_command(c.id, crate::workspace::ribbon_button_label(c)),
    }
}

/// A command's name as the ribbon says it beside its button: in its tooltip, and for a
/// button painted over its panel. The label the command shows now, from the command's own
/// entry ([`SolveApp::tr_command`]), so the tooltip reads as the button does.
fn ribbon_command_name(app: &SolveApp, command: &solidcraft_engine::CommandSpec) -> &'static str {
    app.tr_command(command.id, crate::render_workspace::interactive_command_info(app, command).label)
}

/// The effect of a command with a tool (Section: pick a plane, OK) stays on after the tool closed.
fn persistent_kept(app: &SolveApp, id: &str) -> bool {
    KEPT_WITH_TOOL.contains(&id) && persistent_pressed(app, id) && running_command(app).as_deref() != Some(id)
}

/// The persistent commands whose effect is made in a tool confirmed with OK.
const KEPT_WITH_TOOL: &[&str] = &["inspect.section"];

pub(crate) fn persistent_button_name(app: &SolveApp, command: &solidcraft_engine::CommandSpec) -> String {
    let info = crate::render_workspace::interactive_command_info(app, command);
    app.tr_command(command.id, button_label(command, info.label)).to_string()
}

fn persistent_hint(app: &SolveApp, command: &solidcraft_engine::CommandSpec, enabled: bool) -> Option<String> {
    (enabled
        && command.id != COMPONENT_COLORS
        && command.id != SURFACE_TYPES
        && command.id != state::WELD_CHECK
        && persistent_pressed(app, command.id))
    .then(|| {
        let name = persistent_button_name(app, command);
        tr!(solidcraft_ui_text::Locale::for_language(&app.preferences.language), "ui.viewport_status_clear_hint", name = &name)
    })
}

/// A ribbon button or grid icon whose command has a persistent effect, painted after every
/// command of the pass ran ([`ribbon::paint_deferred`]). These records never survive the frame.
struct PersistentRibbonPaint {
    command: &'static solidcraft_engine::CommandSpec,
    deferred: ribbon::Deferred,
    label: Option<String>,
    enabled: bool,
    disabled: Option<String>,
}

fn paint_persistent_ribbon(app: &SolveApp, ui: &egui::Ui, paints: Vec<PersistentRibbonPaint>, tab: &str, namespace: &str) {
    let t = Tokens::get();
    let pressed = app.preferences.persistent_ribbon_pressed;
    let mut tips = Vec::new();
    let items = paints
        .into_iter()
        .map(|paint| {
            let id = paint.command.id;
            let checkable = pressed && persistent_available(app, id);
            let name = if checkable { persistent_button_name(app, paint.command) } else { ribbon_command_name(app, paint.command).to_string() };
            let look = ribbon::DeferredLook {
                id: id.to_string(),
                selected: persistent_pressed(app, id),
                kept: persistent_kept(app, id),
                // Resolve the genuine live tool after dispatch too: a click may have ended it.
                // The compatibility presentation keeps its original transient recipe.
                running: pressed && app.tool.as_ref().is_some_and(|tool| tool.cmd == crate::sketch3d::tool_command(app, id)),
                focus_ring: pressed,
                label: paint.label,
                enabled: paint.enabled,
                name,
                checkable,
                accent: crate::workspace::tab_accent(&t, tab),
            };
            tips.push((paint.deferred.response.clone(), paint.command, paint.disabled));
            (paint.deferred, look)
        })
        .collect();
    ribbon::paint_deferred(ui, items, namespace);
    for (response, command, disabled) in tips {
        let _ = ribbon_tooltip(app, response, command, disabled.as_deref());
    }
}

/// A ribbon tab's name wherever the tab is named (its tab, the toolbar's menu, Preferences): the
/// name the person gave it in Customize Toolbar's saved settings, else its own [`ribbon_label`].
pub(crate) fn tab_title(app: &SolveApp, tab: &str) -> String {
    app.toolbar_custom.tab_names.get(tab).cloned().unwrap_or_else(|| ribbon_label(app, tab))
}

/// Ribbon headings use the translated labels, with normal word casing instead of registry caps.
pub(crate) fn ribbon_label(app: &SolveApp, label: &str) -> String {
    let label = crate::workspace::word_cased(app.tr_label(crate::workspace::tab_label(label)));
    // Partial catalogs may already translate the word-cased name (for example "Model").
    app.tr_label(&label).to_string()
}

/// SKETCH while editing a sketch, ASSEMBLE MODE while Assemble mode runs, and SHEET METAL while a
/// sheet body is active take the contextual tab style; SHEET METAL is an ordinary tab otherwise.
/// WELDMENTS selects itself on a frame member but keeps the ordinary tab look, as MODEL has when
/// selected.
pub(crate) fn contextual_tab(app: &SolveApp, tab: &str) -> bool {
    crate::environment::is_tab(tab) || (tab == "SHEET METAL" && crate::workspace::sheet_body(app).is_some())
}

/// The names a tab is also published under: the tabs it took over.
fn tab_aliases(tab: &str) -> &'static [&'static str] {
    match tab {
        "MODEL" => &["SOLID", "PLASTIC"],
        "SURFACE" => &["MESH"],
        "MANAGE" => &["UTILITIES"],
        _ => &[],
    }
}

/// Where SolidCraft's tab row publishes its parts (scripts and scenarios use these names).
const TAB_HANDLES: ribbon::TabHandles<'static> =
    ribbon::TabHandles { tab: "tab:", tab_rect: "toolbar_tab:", add: "ribbon:add_tab", action: "ribbon:" };

/// The Render workspace's job buttons after the search field.
pub(crate) const RENDER_JOBS: [&str; 2] = ["render.start", "render.cancel"];

/// Plugin workspaces draw a separate, manifest-owned ribbon.
pub(crate) fn builtin_ribbon_tabs(app: &SolveApp) -> Vec<&'static str> {
    if crate::plugin_workspaces::active_id(app).is_some() { Vec::new() } else { crate::workspace::visible_tabs(app) }
}

/// Returns `Some(already shown)` when a tab was clicked.
fn ribbon_tabs(app: &mut SolveApp, ui: &mut egui::Ui, row: Rect) -> Option<bool> {
    let t = Tokens::get();
    let ids = builtin_ribbon_tabs(app);
    let labels: Vec<String> = ids.iter().map(|tab| tab_title(app, tab)).collect();
    let render = crate::render_workspace::active(app);
    // The application bar may hold the search field instead ([`HeaderLayout`]): the tabs then
    // run to the row's end.
    let in_ribbon = !search_in_header(app);
    let job_labels = [app.tr_label("Render").to_string(), app.tr_label("Cancel").to_string()];
    let jobs: Vec<(&str, &str, Result<(), String>)> = if render {
        RENDER_JOBS.iter().zip(&job_labels).map(|(id, label)| (*id, label.as_str(), crate::render_workspace::job_ready(app, id))).collect()
    } else {
        Vec::new()
    };
    let add_tip = tr!(app, "prefs.toolbar_tabs").to_string();
    let out = {
        let row_data = ribbon::Tabs {
            tabs: ids
                .iter()
                .zip(&labels)
                .map(|(id, label)| ribbon::Tab {
                    id,
                    label,
                    accent: crate::workspace::tab_accent(&t, id),
                    contextual: contextual_tab(app, id),
                    aliases: tab_aliases(id),
                })
                .collect(),
            active: &app.ui.tab,
            // A plus after the last tab opens the toolbar's menu, so tabs can be shown or hidden
            // without knowing about the right-click; it stays when every tab is hidden. The
            // Render workspace's one tab can't be hidden.
            add: (!render).then_some(add_tip.as_str()),
            menu_open_from: &|rect| crate::context_menu::open_from(app, rect, &crate::context_menu::Target::Toolbar),
            search_width: if in_ribbon {
                crate::ui_kit::CommandSearch::closed_width(ui.ctx(), crate::keymap::display_for(app, "ui.palette").as_deref())
            } else {
                0.0
            },
            fold_search: ui.ctx().content_rect().width() < crate::small_window::FULL_LAYOUT.x,
            buttons: jobs
                .iter()
                .map(|(id, label, ready)| ribbon::TabButton { id, label, ready: ready.as_ref().map(|_| ()).map_err(String::as_str) })
                .collect(),
            floating: Container::for_layout(app.ui.layout, Surface::Panel).floating(),
            underline: (crate::environment::is_tab(&app.ui.tab) || app.ui.tab == "SHEET METAL").then(|| panel_accent(&t, &app.ui.tab, "")),
            handles: TAB_HANDLES,
        };
        ribbon::tabs(ui, &row_data, row)
    };
    // The single editor is drawn on the foreground layer by shortcut_box::show, so it
    // can grow over the ribbon without being clipped to the tab row.
    if in_ribbon {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("sc_ribbon_search"), out.search));
    }
    let mut clicked = None;
    for action in out.actions {
        match action {
            ribbon::TabAction::Select { index, already } => {
                if let Some(tab) = ids.get(index) {
                    clicked = Some(already);
                    app.ui.tab = tab.to_string();
                    // Floating ribbons draw after the viewport. An instant surface switch
                    // needs one more pass too; settled tabs never schedule their own frames.
                    ui.ctx().request_repaint();
                }
            }
            ribbon::TabAction::Menu { at } => crate::context_menu::open_for(app, at, crate::context_menu::Target::Toolbar),
            ribbon::TabAction::Add { rect } => {
                crate::context_menu::toggle_for(app, rect, rect.left_bottom(), crate::context_menu::Target::Toolbar);
            }
            ribbon::TabAction::Run { id } => app.start(&id),
        }
    }
    clicked
}

pub(crate) fn shell_cards(app: &SolveApp, available: Rect) -> crate::ui_kit::Cards {
    if crate::render_workspace::active(app) {
        crate::ui_kit::StageBar::cards(available, app.ui.layout)
    } else {
        crate::ui_kit::Cards::new(available, app.ui.layout, reserved_height(app), WORKSPACE_WIDTH)
    }
}

/// The ribbon is folded to its tab row (`ribbon_tabs_only`, #10112), by the preference or for a
/// short window. The Render workspace keeps its own stage bar whole.
pub(crate) fn tabs_only(app: &SolveApp) -> bool {
    (app.preferences.ribbon_tabs_only || !app.shell.small_window.bands.panels) && !crate::render_workspace::active(app)
}

/// The ribbon's buttons carry their labels: the preference, unless the window is too short.
pub(crate) fn labels(app: &SolveApp) -> bool {
    app.preferences.ribbon_labels && app.shell.small_window.bands.labels
}

/// The height the ribbon keeps from the view: the tab row alone while it is folded, whose panels
/// then open over the view.
pub(crate) fn reserved_height(app: &SolveApp) -> f32 {
    if tabs_only(app) { TAB_ROW_HEIGHT + 1.0 } else { ribbon_height(labels(app)) }
}

/// Where one pass of the ribbon draws: the folded tab row, the whole ribbon, or the whole ribbon
/// opened over the view from the folded row.
#[derive(Clone, Copy)]
struct RibbonShape {
    floating: bool,
    cards: crate::ui_kit::Cards,
    r: Rect,
    ws: Rect,
    folded: bool,
}

const POP_OUT_RIBBON: &str = "sc_pop_out_ribbon";

fn pop_out_ribbon_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique((POP_OUT_RIBBON, ctx.viewport_id()))
}

/// The layer a view window's ribbon is drawn on, over its view.
pub(crate) fn pop_out_ribbon_layer(ctx: &egui::Context) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, pop_out_ribbon_id(ctx))
}

pub(crate) fn pop_out_ribbon_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|response| response.layer_id == pop_out_ribbon_layer(ctx))
}

/// The usual full ribbon, painted in its own clipped layer. Its bounding box is an
/// input shield, never an anchored shell card or an obstacle for fit.
pub(crate) fn pop_out_ribbon(app: &mut SolveApp, ui: &mut egui::Ui, content: Rect, fraction: f32, keyboard: bool, reveal_top: Option<f32>) {
    if fraction <= 0.0 || !content.is_positive() {
        app.shell.ribbon_overlay = None;
        return;
    }
    crate::workspace::sync_context(app);
    let t = Tokens::get();
    let layout = app.ui.layout;
    let floating = Container::for_layout(layout, Surface::Panel).floating();
    let render = crate::render_workspace::active(app);
    let (height, margin) = if render {
        (crate::ui_kit::StageBar::HEIGHT, crate::ui_kit::StageBar::gap(layout))
    } else {
        (ribbon_height(labels(app)), Container::for_layout(layout, Surface::Chrome).gap())
    };
    let top = reveal_top.unwrap_or(content.top());
    let slide = (height + 2.0 * margin) * (1.0 - fraction);
    let available = Rect::from_min_max(egui::pos2(content.left(), top - slide), content.right_bottom());
    let cards = if render {
        crate::ui_kit::StageBar::cards(available, layout)
    } else {
        crate::ui_kit::Cards::new(available, layout, height, WORKSPACE_WIDTH)
    };
    let r = if floating || render {
        Rect::from_min_max(cards.workspace.min, cards.ribbon.max)
    } else {
        Rect::from_min_size(available.min, vec2(content.width(), height))
    };
    let clip = Rect::from_min_max(egui::pos2(content.left(), top), content.right_bottom());
    let visible = clip.intersect(r);
    if !visible.is_positive() {
        app.shell.ribbon_overlay = None;
        return;
    }
    let ws = cards.workspace;
    let host = Container::for_layout(layout, Surface::Chrome);
    let previous_cards = std::mem::take(&mut app.shell.cards);
    host.area(pop_out_ribbon_id(ui.ctx())).fixed_pos(visible.min).constrain(false).show(ui.ctx(), |ui| {
        ui.set_min_size(visible.size());
        ui.set_clip_rect(ui.clip_rect().intersect(clip));
        let frame = host.frame(ui.ctx(), t.toolbar, crate::frame::Side::Left);
        if !floating {
            Container::paint_frame(ui.painter(), frame, r);
        }
        if keyboard && ui.is_visible() && !ui.is_sizing_pass() {
            ui.memory_mut(|memory| memory.request_focus(ui.scope_id().with("workspace_switcher")));
        }
        ribbon_contents(app, ui, RibbonShape { floating, cards, r, ws, folded: false });
        if floating {
            for card in [cards.workspace, cards.ribbon] {
                Container::paint_inset(ui.painter(), frame.widget_rect(card), frame);
            }
        }
    });
    app.shell.cards = previous_cards;
    app.shell.ribbon_overlay = Some(visible);
    crate::scenario::publish_rect("ribbon:pop_out", visible);
}

pub fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    crate::workspace::sync_context(app);
    let layout = app.ui.layout;
    let floating = Container::for_layout(layout, Surface::Panel).floating();
    let use_card_bounds = floating || crate::render_workspace::active(app);
    let folded = tabs_only(app);
    if !folded {
        app.ui.ribbon_open = false;
    }
    let available = ui.available_rect_before_wrap();
    let cards = shell_cards(app, available);
    let height = if use_card_bounds { cards.bottom - available.top() } else { reserved_height(app) };
    let fill = if floating { Color32::TRANSPARENT } else { t.toolbar };
    let host = Container::for_layout(layout, Surface::Chrome);
    let ribbon = host.edge("sc_toolbar", Edge::Top);
    let frame = host.edge_frame(fill);
    let mut tab_click = None;
    let chrome = host.show_edge(ui, ribbon.exact_size(height).show_separator_line(false), frame, |ui| {
        let r = if use_card_bounds { Rect::from_min_max(cards.workspace.min, cards.ribbon.max) } else { frame.outer_rect(ui.max_rect()) };
        let ws = if use_card_bounds { cards.workspace } else { Rect::from_min_size(r.left_top(), vec2(WORKSPACE_WIDTH, height - 1.0)) };
        tab_click = ribbon_contents(app, ui, RibbonShape { floating, cards, r, ws, folded });
    });
    if floating {
        let frame = host.frame(ui.ctx(), t.toolbar, crate::frame::Side::Left);
        for card in [cards.workspace, cards.ribbon] {
            Container::paint_inset(ui.painter(), frame.widget_rect(card), frame);
        }
    } else {
        Container::paint_inset(ui.painter(), chrome.response.rect - frame.outer_margin, frame);
    }
    if folded && (app.ui.ribbon_open || tab_click.is_some()) {
        app.ui.ribbon_open = true;
        open_ribbon(app, ui, available, chrome.response.rect);
    }
}

/// The folded ribbon's tab, clicked: its panels open over the view, as the whole ribbon would
/// show them, until a command starts (`SolveApp::start` closes it), the pointer leaves them, a
/// finger taps elsewhere (one lifted has not left them: [`pointer_or_last_touch`]), Escape is
/// pressed or the open tab is clicked again (#10112).
fn open_ribbon(app: &mut SolveApp, ui: &mut egui::Ui, available: Rect, folded: Rect) {
    let t = Tokens::get();
    let layout = app.ui.layout;
    let floating = Container::for_layout(layout, Surface::Panel).floating();
    let full = ribbon_height(labels(app));
    let cards = crate::ui_kit::Cards::new(available, layout, full, WORKSPACE_WIDTH);
    let r = if floating {
        Rect::from_min_max(cards.workspace.min, cards.ribbon.max)
    } else {
        Rect::from_min_size(folded.min, vec2(folded.width(), full))
    };
    let ws = if floating { cards.workspace } else { Rect::from_min_size(r.left_top(), vec2(WORKSPACE_WIDTH, full - 1.0)) };
    let host = Container::for_layout(layout, Surface::Chrome);
    let mut tab_click = None;
    host.area(egui::Id::unique("sc_ribbon_open")).fixed_pos(r.min).show(ui.ctx(), |ui| {
        ui.set_min_size(r.size());
        if !floating {
            let frame = host.frame(ui.ctx(), t.toolbar, crate::frame::Side::Left);
            Container::paint_frame(ui.painter(), frame, r);
        }
        tab_click = ribbon_contents(app, ui, RibbonShape { floating, cards, r, ws, folded: false });
        if tab_click.is_some() {
            // The other tab's panels are drawn now; the old tab's open drop-down is gone with them.
            ui.ctx().data_mut(|d| d.remove::<egui::Id>(egui::Id::unique("sc_panel_open")));
        }
        if floating {
            let frame = host.frame(ui.ctx(), t.toolbar, crate::frame::Side::Left);
            for card in [cards.workspace, cards.ribbon] {
                Container::paint_inset(ui.painter(), frame.widget_rect(card), frame);
            }
        }
    });
    crate::scenario::publish_rect("ribbon:open", r);
    let ctx = ui.ctx().clone();
    // A panel's drop-down, a menu or a dragged button keep the panels open while the pointer is
    // on them, away from the panels.
    let busy = ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open")).is_some())
        || ui_kit::Menu::any_open(&ctx)
        || ctx.any_popup_open()
        || app.plugin_menu.open
        || app.viewport.context_menu.is_some()
        || ribbon::dragging(&ctx);
    let left = pointer_or_last_touch(&ctx).is_none_or(|p| !r.expand(t.space_4).contains(p));
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if tab_click == Some(true) || (!busy && (left || escape)) {
        app.ui.ribbon_open = false;
        ctx.request_repaint();
    }
}

/// Where the pointer is, or where the last finger was lifted: a lifted finger leaves egui no pointer,
/// as a mouse leaving the window does (#39090). Called on each frame the folded ribbon's panels are
/// open, the one whose tap opened them included. `None` once a mouse has left the window.
fn pointer_or_last_touch(ctx: &egui::Context) -> Option<egui::Pos2> {
    let id = egui::Id::unique("sc_ribbon_last_touch");
    let mut last_touch = ctx.data(|d| d.get_temp::<egui::Pos2>(id));
    let pointer = ctx.input(|i| {
        let pointer = i.pointer.latest_pos();
        let mut finger_down = i.any_touches();
        if pointer.is_some() && !finger_down {
            // A mouse has taken over from the finger.
            last_touch = None;
        }
        // In order, as a mouse can come and leave the window within one frame. A finger moves the
        // pointer too, but only while it is down, or to the place where it was lifted.
        for event in &i.events {
            match event {
                egui::Event::Touch { phase, pos, .. } => {
                    finger_down = matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::Move);
                    last_touch = Some(*pos);
                }
                egui::Event::PointerMoved(to) if !finger_down && last_touch != Some(*to) => last_touch = None,
                _ => {}
            }
        }
        pointer
    });
    ctx.data_mut(|d| match last_touch {
        Some(at) => {
            d.insert_temp(id, at);
        }
        None => d.remove::<egui::Pos2>(id),
    });
    pointer.or(last_touch)
}

/// One ribbon button as SolidCraft sees it: the command pinned there, the one a click runs (a
/// family's chosen variant), and the component's data for it.
struct PanelButton<'a> {
    node: &'a Node,
    shortcut: Option<&'a str>,
    split: Option<&'a Node>,
    pinned: &'static solidcraft_engine::CommandSpec,
    selected: &'static solidcraft_engine::CommandSpec,
    /// The family whose first variant is pinned here: its variants' menu hangs under the button.
    family: Option<&'static crate::sketch_families::Family>,
    /// The commands the button stands for in its panel's drop-down.
    covers: &'static [&'static str],
    label: String,
    name: String,
    icon: &'a str,
    size: ButtonSize,
    enabled: bool,
    pressed: bool,
    exit: bool,
    persistent: bool,
    disabled: Option<String>,
    /// Drawn faded: a planned tool that opens nothing yet.
    coming_soon: bool,
    split_title: String,
    split_name: String,
}

impl PanelButton<'_> {
    fn ribbon(&self) -> ribbon::Button<'_> {
        ribbon::Button {
            id: self.pinned.id,
            run: self.selected.id,
            label: &self.label,
            name: &self.name,
            icon: self.icon,
            size: self.size,
            planned: self.coming_soon,
            enabled: self.enabled,
            pressed: self.pressed,
            exit: self.exit,
            split: self.split.map(|set| ribbon::Split {
                key: self.family.map_or(set.id.as_str(), |f| f.label),
                title: &self.split_title,
                name: &self.split_name,
            }),
            app_paints: self.persistent,
            covers: self.covers,
        }
    }
}

/// One panel of the tab as the ribbon component's group.
struct Panel<'a> {
    section: &'a Node,
    panel: &'static str,
    key: String,
    label: String,
    tip: String,
    popup_id: egui::Id,
    commands: Vec<&'static str>,
    icon: Option<&'static str>,
    enabled: bool,
    open: bool,
    large: Vec<PanelButton<'a>>,
    gallery: Vec<PanelButton<'a>>,
}

/// The ribbon's Plugins group (Model tab): commands and explicitly declared plugin menus.
struct PluginGroup {
    label: String,
    tip: String,
    buttons: Vec<crate::plugin_menu::RibbonButton>,
    all: Vec<crate::plugin_menu::RibbonButton>,
    sizes: Vec<ButtonSize>,
}

/// The tab's panels for one pass of the ribbon, as the component's data.
struct RibbonPanels<'a> {
    panels: Vec<Panel<'a>>,
    /// The Plugins group after the ordinary panels and before the exit panel, when present.
    plugins: Option<PluginGroup>,
    /// The last panel is an exit group, pinned at the right.
    exit: bool,
    running: Option<String>,
    /// Galleries of small icons (the `ribbon_small_icons` preference).
    small_icons: bool,
}

pub(crate) fn children(node: &Node) -> &[Node] {
    match &node.kind {
        NodeKind::Group { children, .. } | NodeKind::ActionSet { children, .. } | NodeKind::Menu { children, .. } => children,
        _ => &[],
    }
}

fn command_action(node: &Node) -> Option<(&CatalogAction, &'static solidcraft_engine::CommandSpec)> {
    let NodeKind::Action(action) = &node.kind else { return None };
    let ActionRef::Command { id, .. } = &action.action else { return None };
    Some((action, solidcraft_engine::find_command(id)?))
}

pub(crate) fn disabled_reason(action: &CatalogAction) -> Option<String> {
    match &action.availability {
        Availability::Disabled(why) => Some(resolve(why)).filter(|s| !s.is_empty()),
        _ => None,
    }
}

pub(crate) fn tab_sections<'a>(root: &'a Node, tab: &str) -> &'a [Node] {
    let key = tab.to_ascii_lowercase().replace(' ', "_");
    children(root).iter().find(|n| n.id.as_str().rsplit('/').next() == Some(&key)).map(children).unwrap_or_default()
}

impl<'n> RibbonPanels<'n> {
    fn new(app: &SolveApp, ui: &egui::Ui, tab: &str, sections: &'n [Node], painter: &egui::Painter) -> Self {
        let labels = labels(app);
        let open_menu = ui.ctx().data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open")));
        // The legacy section keys still identify customization, drag targets and
        // geometry (collapsed icon, search highlight and total in the tooltip).
        let layout = crate::toolbar_custom::shared_panel_lists(tab, app.preferences.legacy_surface_toolbar);
        let mut panels = Vec::new();
        for section in sections {
            let NodeKind::Group { label: Some(label), children: sets, .. } = &section.kind else { continue };
            let key = section.id.as_str().rsplit('/').next().unwrap_or_default().replace('_', " ").replace(":26", "&").to_ascii_uppercase();
            let Some(&(panel, ref commands, _)) = layout.iter().find(|(name, ..)| *name == key) else { continue };
            let commands = commands
                .iter()
                .copied()
                .filter(|c| app.preferences.sketch_construction_lines || solidcraft_engine::cmd::construction_line_mode(c.id).is_none());
            let first_command = commands.clone().next();
            let commands: Vec<_> = commands.map(|c| c.id).collect();
            let mut large = Vec::new();
            let mut gallery = Vec::new();
            for set in sets {
                let NodeKind::ActionSet { purpose, label: title, children, .. } = &set.kind else { continue };
                for node in children {
                    if node.hints.priority == Some(Priority::Overflow) {
                        continue;
                    }
                    let Some((action, selected)) = command_action(node) else { continue };
                    if action.availability == Availability::Hidden {
                        continue;
                    }
                    let split = matches!(purpose, ActionSetPurpose::Split { default } if default == &node.id).then_some(set);
                    let family = split.and_then(|_| crate::sketch_families::family(selected.id));
                    let pinned = split
                        .and_then(|_| children.iter().find(|n| n.hints.priority == Some(Priority::Overflow)))
                        .and_then(command_action)
                        .map_or(selected, |(_, c)| c);
                    let cell = *purpose == ActionSetPurpose::Gallery;
                    let persistent = !cell && persistent_available(app, selected.id);
                    let label = resolve(&action.label);
                    let split_title = title.as_ref().map(resolve).unwrap_or_default();
                    let size = if cell {
                        ButtonSize { width: 0.0, min_width: 0.0 }
                    } else if labels {
                        // Playback switches its face to Stop History while running, but
                        // retains the width of Play History. Splits keep their family width.
                        let sizing = if split.is_some() {
                            split_title.as_str()
                        } else if pinned.id == "timeline.play" {
                            ribbon_size_label(app, pinned, None)
                        } else {
                            &label
                        };
                        ButtonSize { width: ribbon::button_width(painter, sizing), min_width: BUTTON_MIN_WIDTH }
                    } else {
                        let width = if split.is_some() { 50.0 } else { 40.0 };
                        ButtonSize { width, min_width: width }
                    };
                    let button = PanelButton {
                        node,
                        shortcut: action.shortcut.as_deref(),
                        split,
                        pinned,
                        selected,
                        family,
                        covers: crate::sketch_families::family(pinned.id)
                            .filter(|_| !cell && tab == "SKETCH" && panel == "CREATE")
                            .map_or(&[], |f| f.commands),
                        name: action.help.as_ref().map(resolve).unwrap_or_else(|| label.clone()),
                        label,
                        icon: action.icon.as_ref().map_or("", |i| i.0.as_str()),
                        size,
                        enabled: action.availability == Availability::Enabled,
                        pressed: action.pressed && !(persistent && app.preferences.persistent_ribbon_pressed),
                        exit: *purpose == ActionSetPurpose::Exit
                            && matches!(
                                selected.id,
                                "sketch.finish"
                                    | "sketch.finish_auto_constrain"
                                    | "sketch.cancel"
                                    | "component.activate.parent"
                                    | "component.finish_edit"
                            ),
                        persistent,
                        disabled: disabled_reason(action),
                        coming_soon: coming_soon(app, selected),
                        split_title,
                        split_name: family.map(|f| app.tr_label(f.label).to_owned()).unwrap_or_default(),
                    };
                    if cell { gallery.push(button) } else { large.push(button) }
                }
            }
            let popup_id = ui.scope_id().with(("panel_menu", tab, panel));
            panels.push(Panel {
                section,
                panel,
                key: format!("{tab}:{panel}"),
                label: resolve(label),
                tip: format!("{} ({})", app.tr_label(panel), (large.len() + gallery.len()).max(commands.len())),
                icon: large.first().or(gallery.first()).map(|b| b.pinned).or(first_command).map(|c| c.icon),
                enabled: !commands.is_empty() || panel == "SELECT",
                commands,
                open: open_menu == Some(popup_id),
                popup_id,
                large,
                gallery,
            });
        }
        // An exit group shown last is pinned at the right; the caller leaves out the ones with
        // nothing to leave (`panel_shown`).
        let exit = panels
            .last()
            .is_some_and(|p| children(p.section).iter().any(|s| matches!(s.kind, NodeKind::ActionSet { purpose: ActionSetPurpose::Exit, .. })));
        let all = if tab == "MODEL" { crate::plugin_menu::ribbon_buttons(app) } else { Vec::new() };
        // The personal unpinned list takes commands and declared groups off; a screen's button stays.
        let buttons: Vec<_> = all.iter().filter(|b| b.pin.as_deref().is_none_or(|pin| app.toolbar_custom.plugin_pinned(pin))).cloned().collect();
        let plugins = (!all.is_empty()).then(|| PluginGroup {
            label: tr!(app, "ui.plugins").to_string(),
            tip: format!("{} ({})", tr!(app, "ui.plugins"), all.len()),
            sizes: buttons
                .iter()
                .map(|b| {
                    if labels {
                        ButtonSize { width: ribbon::button_width(painter, &b.label), min_width: BUTTON_MIN_WIDTH }
                    } else {
                        ButtonSize { width: 40.0, min_width: 40.0 }
                    }
                })
                .collect(),
            buttons,
            all,
        });
        RibbonPanels {
            panels,
            plugins,
            exit,
            running: if app.preferences.ribbon_reveal { running_command(app) } else { None },
            small_icons: app.preferences.ribbon_small_icons,
        }
    }

    fn row<'a>(
        &'a self,
        accent: solidcraft_theme::TabAccent,
        labels: bool,
        reveal: Option<ribbon::Reveal<'a>>,
        more_tip: &'a str,
    ) -> ribbon::Row<'a> {
        let mut row = ribbon::Row {
            groups: self
                .panels
                .iter()
                .map(|p| ribbon::Group {
                    key: &p.key,
                    name: p.panel,
                    label: &p.label,
                    tip: &p.tip,
                    buttons: p.large.iter().map(PanelButton::ribbon).collect(),
                    cells: p.gallery.iter().map(PanelButton::ribbon).collect(),
                    commands: p.commands.clone(),
                    icon: p.icon,
                    enabled: p.enabled,
                    open: p.open,
                    running: self.running.as_deref(),
                    more: Vec::new(),
                })
                .chain(self.plugins.iter().map(|g| {
                    let button = |(b, size): (&'a crate::plugin_menu::RibbonButton, &ButtonSize)| ribbon::Button {
                        id: &b.id,
                        run: &b.id,
                        label: &b.label,
                        name: &b.name,
                        icon: &b.icon,
                        size: *size,
                        planned: false,
                        enabled: true,
                        pressed: false,
                        exit: false,
                        split: b.id.starts_with(crate::plugin_menu::RIBBON_GROUP_PREFIX).then_some(ribbon::Split {
                            key: &b.id,
                            title: &b.label,
                            name: &b.name,
                        }),
                        app_paints: false,
                        covers: &[],
                    };
                    ribbon::Group {
                        key: "MODEL:PLUGINS",
                        name: &g.label,
                        label: &g.label,
                        tip: &g.tip,
                        buttons: g.buttons.iter().zip(&g.sizes).map(button).collect(),
                        cells: Vec::new(),
                        commands: g.all.iter().map(|b| b.id.as_str()).collect(),
                        icon: Some("prefs_plugins"),
                        // Its label (and its collapsed button) opens the Plugins menu below it,
                        // which lists every command, the ones a narrow ribbon leaves out too.
                        enabled: true,
                        open: false,
                        running: None,
                        more: g
                            .all
                            .iter()
                            .map(|b| {
                                let mut item = ui_kit::Item::action(&b.id, &b.label, &b.icon);
                                item.tip = Some(b.name.clone());
                                item
                            })
                            .collect(),
                    }
                }))
                .collect(),
            labels,
            small_icons: self.small_icons,
            accent,
            exit: self.exit,
            reveal,
            more_tip,
            handles: RIBBON_HANDLES,
        };
        if self.exit
            && self.plugins.is_some()
            && let Some(tail) = row.groups.get_mut(self.panels.len().saturating_sub(1)..)
        {
            // The component reserves the last group's room for leaving the edit.
            tail.rotate_right(1);
        }
        row
    }

    /// The Plugins group's place in the drawn row, before the exit when one is present.
    fn plugin_group(&self) -> Option<usize> {
        self.plugins.as_ref().map(|_| self.panels.len().saturating_sub(usize::from(self.exit)))
    }

    /// Map a drawn group back to the built-in panel list, which does not contain Plugins.
    fn panel_index(&self, group: usize) -> Option<usize> {
        let index = match self.plugin_group() {
            Some(plugin) if group == plugin => return None,
            Some(plugin) if group > plugin => group.checked_sub(1)?,
            _ => group,
        };
        self.panels.get(index).map(|_| index)
    }

    /// The id of panel `group`'s drop-down.
    fn popup_id(&self, group: usize) -> Option<egui::Id> {
        self.panels.get(self.panel_index(group)?).map(|p| p.popup_id)
    }

    /// The plugin command button the component drew as `drawn`, when it is one.
    fn plugin_button(&self, drawn: &ribbon::Drawn) -> Option<&crate::plugin_menu::RibbonButton> {
        if Some(drawn.group) != self.plugin_group() || drawn.cell {
            return None;
        }
        self.plugins.as_ref()?.buttons.get(drawn.index)
    }

    /// The panel button the component drew as `drawn`.
    fn panel_button(&self, drawn: &ribbon::Drawn) -> Option<&PanelButton<'n>> {
        let panel = self.panels.get(self.panel_index(drawn.group)?)?;
        if drawn.cell { panel.gallery.get(drawn.index) } else { panel.large.get(drawn.index) }
    }
}

/// Where SolidCraft's ribbon publishes its parts (scripts and scenarios use these names).
pub(crate) const RIBBON_HANDLES: ribbon::Handles<'static> = ribbon::Handles {
    button: &["toolbar:", "button:"],
    button_rect: "button:",
    split: "family:",
    cell: &["toolbar:", "button:", "ribbon:constraint:"],
    collapsed: "collapsed:",
    section: "panel:",
    section_target: "ribbon:section:",
    group: "panel:",
    running: "ribbon:running_section:",
    reveal: "ribbon:reveal",
    more: "toolbar:overflow",
    more_row: "toolbar:",
    collapsed_count: "toolbar_collapsed",
    more_count: "toolbar_more",
    trimmed_count: "toolbar_trimmed",
    drag: "toolbar_drag",
    drag_remove: "toolbar_drag:remove",
};

/// One panel of a tab: its name, every command and the buttons it shows.
pub(crate) type PanelList = (&'static str, Vec<&'static solidcraft_engine::CommandSpec>, Vec<&'static solidcraft_engine::CommandSpec>);

/// Ordered sections, all menu commands and promoted buttons, before the host fits its width.
pub(crate) fn ribbon_panels(app: &SolveApp, tab: &str) -> Vec<PanelList> {
    crate::toolbar_custom::panel_lists_for(app, tab)
        .into_iter()
        .filter(|(panel, _, _)| panel_shown(app, tab, panel))
        .map(|(panel, mut cmds, promote)| {
            let promote =
                if tab == "SKETCH" && panel == "CREATE" && !app.preferences.sketch_construction_lines { promote.saturating_sub(1) } else { promote };
            if !app.preferences.sketch_construction_lines {
                cmds.retain(|c| solidcraft_engine::cmd::construction_line_mode(c.id).is_none());
            }
            let mut shown = crate::toolbar_custom::buttons(app, tab, panel, &cmds, promote);
            // Gallery cells are painted together after the large buttons, in their order.
            let cells = crate::toolbar_custom::gallery_cells(app, tab, panel, &shown);
            shown.sort_by_key(|c| cells.iter().position(|g| g.id == c.id).map_or(0, |i| i + 1));
            (panel, cmds, shown)
        })
        .collect()
}

/// The default sketch family pin follows its remembered variant. An explicit variant pin stays exact.
pub(crate) fn ribbon_button(
    app: &SolveApp,
    tab: &str,
    panel: &str,
    c: &'static solidcraft_engine::CommandSpec,
) -> (Option<&'static crate::sketch_families::Family>, &'static solidcraft_engine::CommandSpec) {
    let family = crate::sketch_families::family(c.id).filter(|f| tab == "SKETCH" && panel == "CREATE" && f.commands.first().copied() == Some(c.id));
    (family, family.and_then(|f| app.preferences.sketch_variants.selected(f)).unwrap_or(c))
}

pub(crate) fn button_label<'a>(command: &'a solidcraft_engine::CommandSpec, current: &'a str) -> &'a str {
    let label = crate::workspace::ribbon_button_label(command);
    if label == command.label { current } else { label }
}

pub(crate) fn button_icon(id: &str, icon: &'static str) -> &'static str {
    if id == "sketch.finish" { "finish" } else { icon }
}

/// One pass of the ribbon in `shape`. Returns `Some(already shown)` when a tab was clicked.
fn ribbon_contents(app: &mut SolveApp, ui: &mut egui::Ui, shape: RibbonShape) -> Option<bool> {
    let t = Tokens::get();
    let layout = app.ui.layout;
    let host = Container::for_layout(layout, Surface::Chrome);
    let labels = labels(app);
    let group_height = if labels { GROUP_HEIGHT } else { ICON_GROUP_HEIGHT };
    let RibbonShape { floating, cards, r, ws, folded } = shape;
    {
        let ribbon_left = if floating { cards.ribbon.left() } else { ws.right() };
        if floating {
            for card in [ws, cards.ribbon] {
                let fill =
                    if crate::render_workspace::active(app) && card == ws { solidcraft_theme::TabAccent::current(ui.ctx()).soft } else { t.toolbar };
                let frame = host.frame(ui.ctx(), fill, crate::frame::Side::Left);
                host.paint_background(ui.painter(), frame, card);
                // Blank card space owns clicks as well as its buttons.
                ui.interact(card, ui.scope_id().with(("shell_card", card.left().to_bits())), Sense::click_and_drag());
            }
            if !crate::render_workspace::active(app) {
                crate::scenario::publish_rect("ribbon:card", cards.ribbon);
            }
        }
        app.shell.cards = vec![ws, Rect::from_min_max(pos2(ribbon_left, r.top()), r.max)];
        if crate::render_workspace::active(app) {
            ui.set_clip_rect(ui.clip_rect().intersect(r));
        }
        let painter = ui.painter().clone();
        let bg = ui.interact(if floating { cards.ribbon } else { r }, ui.scope_id().with("toolbar_bg"), Sense::click());
        if bg.secondary_clicked() {
            crate::context_menu::open_for(app, bg.interact_pointer_pos().unwrap_or(r.left_bottom()), crate::context_menu::Target::Toolbar);
        }
        let render = crate::render_workspace::active(app);
        let drawing = crate::drawing_workspace::active(app) || crate::workspace::sheet_scope(app);
        let plugin_workspace = app.plugin_workspaces.active_label();
        let switcher = app_bar::Switcher {
            name: if let Some((name, _)) = plugin_workspace.as_ref() {
                name
            } else if render {
                tr!(app, "ui.render")
            } else if drawing {
                app.tr_label("Drawing")
            } else {
                tr!(app, "ui.design")
            },
            caption: tr!(app, "ui.ribbon_workspace"),
            icon: if let Some((_, icon)) = plugin_workspace.as_ref() {
                icon
            } else if render {
                "ws_render"
            } else if drawing {
                "ws_drawing"
            } else {
                "ws_design"
            },
            tip: tr!(app, "ui.change_workspace"),
            open: app.viewport.context_menu.is_some()
                && matches!(app.menu.target, crate::context_menu::Target::Workspace | crate::context_menu::Target::WorkspaceOptions),
            floating,
            labels,
            folded,
            stage: render,
            accent: if render { solidcraft_theme::TabAccent::current(ui.ctx()).color } else { t.accent },
            handle_rect: "workspace_switcher",
            handle_target: "ribbon:workspace",
        };
        let click = app_bar::switcher(ui, &switcher, ws);
        if click.picked {
            crate::context_menu::toggle_for(app, ws, ws.left_bottom(), crate::context_menu::Target::Workspace);
        }
        if let Some(at) = click.options {
            crate::context_menu::open_for(app, at, crate::context_menu::Target::WorkspaceOptions);
        }
        crate::scenario::publish_rect("toolbar", r);
        if crate::plugin_workspaces::active_id(app).is_some() {
            return crate::plugin_workspaces::ribbon(app, ui, Rect::from_min_max(pos2(ribbon_left, r.top()), r.max), folded);
        }
        if render {
            crate::render_ui::stage_bar(app, ui, cards.ribbon);
            return None;
        }
        let tab_click = ribbon_tabs(app, ui, Rect::from_min_max(pos2(ribbon_left, r.top()), pos2(r.right(), r.top() + TAB_ROW_HEIGHT)));
        if folded {
            crate::scenario::publish_rect("ribbon:folded", r);
            return tab_click;
        }
        // Panels.
        let tab = app.ui.tab.clone();
        // The command the search points out (#7287): a preview while a result is hovered, or the
        // short pulse after starting one.
        let now = ui.input(|i| i.time);
        let reveal = app.sbox.reveal.clone().filter(|r| r.preview || now - r.since < crate::shortcut_box::REVEAL_PULSE);
        let pulse = reveal.as_ref().map_or(0.0, |r| r.strength(now, ui.ctx().global_style().animation_time > 0.0));
        if reveal.is_some() {
            ui.ctx().request_repaint();
        }
        let mut persistent_paints = Vec::new();
        let top = r.top() + TAB_ROW_HEIGHT;
        let mut drop: Option<(String, &'static str, Option<String>)> = None;
        // A command's menu to open, and whether the drop-down stays open under it (its ⋯).
        let mut menu: Option<(egui::Pos2, &'static str, bool)> = None;
        // A drop-down row's pin icon clicked: pin or unpin that command.
        // A command dragged to another place in its own drop-down: (panel, command, before).
        let mut menu_move: Option<(&'static str, &'static str, Option<&'static str>)> = None;
        // The open drop-down (a button dropped on it leaves the toolbar).
        let mut popup_rect: Option<Rect> = None;
        // Search can draw a preview of its own. Only the open panel menu follows the pointer.
        let mut open_panel_menu = None;
        let mut open_panel_pointer_inside = None;
        let mut hovered_panel_menu = None;
        let follow_panel_hover = app.preferences.ribbon_menus_follow_hover
            && ui.input(|i| {
                !i.pointer.any_down()
                    && i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone))
                    && !i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. }))
            })
            && !ribbon::dragging(ui.ctx());
        // Every panel with all its buttons (the user's pins have no cap); a toolbar too narrow
        // for them narrows the buttons, then trims panels into their drop-down and the » menu.
        let catalog = app.ribbon_catalog(ui.ctx());
        let sections = catalog.as_ref().map(|m| tab_sections(&m.root, &tab)).unwrap_or_default();
        let right = r.right();
        if crate::workspace::visible_tabs(app).is_empty() {
            // Every tab is hidden: the ribbon says how to bring them back.
            let at = pos2((ribbon_left + right) / 2.0, top + group_height / 2.0);
            ribbon::text(ui, at, tr!(app, "ui.toolbar_tabs_hidden"), t.font_body, t.text_dim, false);
            crate::scenario::publish_handle("ribbon:tabs_hidden", at);
        }
        let panels = RibbonPanels::new(app, ui, &tab, sections, &painter);
        let more_tip = solidcraft_ui_text::tr_label("More toolbar panels");
        let accent = crate::workspace::tab_accent(&t, &tab);
        let mut row = panels.row(accent, labels, reveal.as_ref().map(|r| ribbon::Reveal { id: r.id, preview: r.preview, strength: pulse }), more_tip);
        let plugin_groups = crate::plugin_slots::ribbon_groups(app, ui, &tab);
        let builtin_groups = row.groups.len();
        row.groups.extend(plugin_groups.iter().map(|group| group.group(ui)));
        if panels.exit && !plugin_groups.is_empty() && builtin_groups > 0 {
            let finish = row.groups.remove(builtin_groups - 1);
            row.groups.push(finish);
        }
        let mut out = {
            let mut more_items = |group: usize| {
                let original = crate::plugin_slots::original_group_index(group, builtin_groups, plugin_groups.len(), panels.exit);
                if Some(original) == panels.plugin_group() {
                    let mut items = crate::plugin_menu::ribbon_pin_rows(app);
                    fn namespace(items: &mut [ui_kit::Item]) {
                        for item in items {
                            if item.children.is_empty() && !item.is_sep() && !item.is_heading() {
                                item.id = format!("plugin_ribbon_menu:{}", item.id);
                            }
                            namespace(&mut item.children);
                        }
                    }
                    namespace(&mut items);
                    return Some(items);
                }
                let p = panels.panels.get(panels.panel_index(original)?)?;
                // Keep width-overflow commands directly accessible.
                Some(p.menu_items(app, &tab, true, &[]))
            };
            ribbon::show(ui, &row, Rect::from_min_max(pos2(ribbon_left, top), r.max), &mut more_items)
        };
        record_command_menu_rows(app, ui, &out.menu_rows);
        for picked in std::mem::take(&mut out.menu_picked) {
            let rect = out.menu_rows.iter().find(|(item, _)| item == &picked).map(|(_, response)| response.rect);
            dispatch_ribbon_menu(app, ui, &picked, rect);
        }
        crate::plugin_slots::restore_group_indices(&mut out, builtin_groups, plugin_groups.len(), panels.exit);
        // The app's part of each button: its hover text, drags, the search's preview, deferred
        // persistent paint and a family's variants menu.
        for d in &mut out.buttons {
            let deferred = d.deferred.take();
            if let Some(b) = panels.plugin_button(d) {
                let _ = plugin_tooltip(app, d.response.clone(), b);
                if d.split.as_ref().is_some_and(|arrow| arrow.clicked()) {
                    out.actions.push(ribbon::Action::Run { id: b.id.clone(), rect: d.whole, place: ribbon::Place::Button });
                }
                continue;
            }
            let Some(b) = panels.panel_button(d) else {
                if let Some(plugin) = d.group.checked_sub(builtin_groups).and_then(|i| plugin_groups.get(i))
                    && let Some(button) = plugin.group(ui).buttons.get(d.index)
                {
                    let _ = d.response.clone().backing_on_hover_text(button.name);
                }
                continue;
            };
            let resp = &d.response;
            if let Some(r) = reveal.as_ref().filter(|r| r.preview) {
                if r.id == b.selected.id {
                    reveal_tooltip(app, ui, d.whole, b.selected, (&b.name, b.shortcut), egui::RectAlign::BOTTOM_START);
                } else if let Some((action, command)) = b.split.into_iter().flat_map(children).filter_map(command_action).find(|(_, c)| c.id == r.id)
                {
                    let name = resolve(&action.label);
                    let shortcut = crate::keymap::display_for(app, command.id);
                    reveal_tooltip(app, ui, d.whole, command, (&name, shortcut.as_deref()), egui::RectAlign::BOTTOM_START);
                }
            }
            if let Some(deferred) = deferred {
                persistent_paints.push(PersistentRibbonPaint {
                    command: b.selected,
                    deferred,
                    label: labels.then(|| persistent_button_name(app, b.selected)),
                    enabled: ui.is_enabled() && b.enabled,
                    disabled: b.disabled.clone(),
                });
            } else {
                let _ = command_tooltip(app, resp.clone(), b.selected, &b.name, b.shortcut, b.disabled.as_deref(), b.enabled);
            }
            if let (Some(arrow), Some(set)) = (&d.split, b.split) {
                if arrow.clicked()
                    && let Some(dropdown) = children(set).iter().find(|n| {
                        matches!(&n.kind,
                    NodeKind::Action(a) if matches!(a.action, ActionRef::Ui(UiAction::OpenMenu { .. })) && a.availability == Availability::Enabled)
                    })
                {
                    app.activate_ribbon_node(ui.ctx(), &dropdown.id, Some(arrow.rect));
                }
                let requested = app.take_ribbon_menu(&set.id);
                if requested.is_none() && !ui_kit::Menu::response_is_open(arrow) {
                    continue;
                }
                let items: Vec<_> = requested
                    .as_deref()
                    .unwrap_or_else(|| children(set))
                    .iter()
                    .filter(|n| n.hints.priority == Some(Priority::Overflow))
                    .filter_map(|n| catalog_item(app, n))
                    .collect();
                let output = ui_kit::Menu::button_items_triggered(arrow, &items, requested.is_some());
                record_command_menu_rows(app, ui, &output.rows);
                if let Some(picked) = output.picked {
                    let rect = output.rows.iter().find(|(item, _)| item.id == picked.id).map(|(_, row)| row.rect);
                    dispatch_ribbon_menu(app, ui, &picked, rect);
                }
            }
        }
        // What was chosen on the row, in order.
        let mut opened = Vec::new();
        let plugin_group = panels.plugin_group();
        for action in std::mem::take(&mut out.actions) {
            if let ribbon::Action::Section { group } | ribbon::Action::Open { group } = action
                && Some(group) == plugin_group
            {
                if let Some(g) = out.groups.iter().find(|g| g.group == group) {
                    crate::plugin_menu::toggle_below(app, ui.ctx(), g.label);
                }
                continue;
            }
            match action {
                ribbon::Action::Run { id, rect, place } => {
                    if crate::plugin_menu::toggle_ribbon_group(app, ui.ctx(), &id, rect) {
                        continue;
                    }
                    // A plugin command's button opens that command's dialog, and nothing else.
                    if crate::plugin_menu::choose_ribbon(app, &id) {
                        continue;
                    }
                    if plugin_groups.iter().any(|group| group.group(ui).commands.contains(&id.as_str())) {
                        crate::plugin_slots::begin(app, &id);
                        continue;
                    }
                    let Some(button) = out.buttons.iter().find(|d| d.whole == rect).and_then(|d| panels.panel_button(d)) else { continue };
                    if matches!(place, ribbon::Place::Button)
                        && button.persistent
                        && app.preferences.persistent_ribbon_pressed
                        && let Some(d) = out.buttons.iter().find(|d| !d.cell && d.whole == rect)
                    {
                        d.response.request_focus();
                    }
                    app.activate_ribbon_node(ui.ctx(), &button.node.id, Some(rect));
                }
                ribbon::Action::Menu { id, at } => {
                    if let Some(command) = solidcraft_engine::find_command(&id) {
                        menu = Some((at, command.id, false));
                    }
                }
                ribbon::Action::Section { group } => {
                    if let Some(plugin) = group.checked_sub(builtin_groups).and_then(|i| plugin_groups.get(i)) {
                        plugin.toggle(ui.ctx(), true);
                        continue;
                    }
                    let Some(popup_id) = panels.popup_id(group) else { continue };
                    ui.ctx().data_mut(|d| {
                        let key = egui::Id::unique("sc_panel_open");
                        if d.get_temp::<egui::Id>(key) == Some(popup_id) {
                            d.remove::<egui::Id>(key);
                        } else {
                            d.insert_temp(key, popup_id);
                        }
                    });
                }
                ribbon::Action::Drop { id, group, before } => {
                    // Plugin buttons stay in their own group; they are not pinned commands.
                    if id.starts_with(crate::plugin_menu::RIBBON_PREFIX) || id.starts_with(crate::plugin_menu::RIBBON_GROUP_PREFIX) {
                        continue;
                    }
                    if let Some(p) = panels.panel_index(group).and_then(|i| panels.panels.get(i)) {
                        drop = Some((id, p.panel, before));
                    }
                }
                ribbon::Action::Open { group } => {
                    if let Some(plugin) = group.checked_sub(builtin_groups).and_then(|i| plugin_groups.get(i)) {
                        plugin.toggle(ui.ctx(), false);
                        continue;
                    }
                    let Some(popup_id) = panels.popup_id(group) else { continue };
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("sc_panel_open"), popup_id));
                    opened.push(group);
                }
            }
        }
        // Each panel's drop-down, and a button dropped on its free space.
        for g in &out.groups {
            if let Some(plugin) = g.group.checked_sub(builtin_groups).and_then(|i| plugin_groups.get(i)) {
                if let Some(popup) = plugin.popup(app, ui, g) {
                    open_panel_menu = Some(popup);
                }
                continue;
            }
            let Some(index) = panels.panel_index(g.group) else { continue };
            let Some(data) = panels.panels.get(index) else { continue };
            let panel = &data.panel;
            let sketch_create = tab == "SKETCH" && *panel == "CREATE";
            let popup_id = data.popup_id;
            let (collapsed, trimmed, lr) = (g.collapsed, g.trimmed, g.label);
            let opened = opened.contains(&g.group);
            if follow_panel_hover && g.hot {
                hovered_panel_menu = Some(popup_id);
            }
            // The commands the ribbon shows as buttons now (a narrow window shows fewer), which
            // `ribbon_menus_skip_pinned` leaves out of the drop-down.
            let on_ribbon: Vec<&str> =
                data.large.iter().take(g.buttons).map(|b| b.pinned.id).chain(data.gallery.iter().filter(|_| g.cells).map(|b| b.pinned.id)).collect();
            let open = ui.ctx().data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open"))) == Some(popup_id);
            // A hovered search result in this drop-down opens it on its row, under the search sheet.
            let previewed = g.previewed && !open;
            if open || previewed {
                let items = data.menu_items(app, &tab, collapsed || trimmed, &on_ribbon);
                let grid = app.preferences.ribbon_icon_grid && *panel != "SELECT";
                let room = model_create_menu_room(ui.ctx().content_rect(), lr);
                // A trimmed or collapsed panel serves as a replacement for its missing
                // ribbon buttons and retains the original flat command list.
                let pinned: Vec<_> = data.large.iter().chain(&data.gallery).map(|b| b.pinned.id).collect();
                let compact = tab == "MODEL" && *panel == "CREATE" && !grid && !collapsed && !trimmed && compact_model_create(&items, room, &pinned);
                let items = if compact { compact_model_create_items(items, &pinned) } else { items };
                if let Some(revealed) = reveal.as_ref().filter(|revealed| revealed.preview) {
                    ui_kit::Menu::reveal(ui.ctx(), popup_id, &items, revealed.id);
                }
                // Large icons (#4739, #25167): the same items in a grid, with the same output.
                let anchor = ui_kit::MenuAnchor::Rect(lr);
                let output = match (open, grid) {
                    (true, false) => ui_kit::Menu::popup(ui.ctx(), popup_id, anchor, &items, opened),
                    (false, false) => ui_kit::Menu::preview(ui.ctx(), popup_id, anchor, &items),
                    (true, true) => ui_kit::Menu::grid_popup(ui.ctx(), popup_id, anchor, &items, opened, &GRID_PIN),
                    (false, true) => ui_kit::Menu::grid_preview(ui.ctx(), popup_id, anchor, &items, &GRID_PIN),
                };
                if let Some(rect) = output.rect {
                    popup_rect = Some(rect);
                    if open {
                        open_panel_menu = Some((popup_id, rect));
                        open_panel_pointer_inside = Some((popup_id, output.inside));
                    }
                    crate::scenario::publish_rect("toolbar_dropdown", rect);
                }
                let mut placed = record_command_menu_rows(app, ui, &output.rows);
                if !sketch_create && !compact {
                    placed.retain(|(id, _)| crate::toolbar_custom::movable_in_menu(&tab, panel, id));
                    if let Some(layer) = output.rows.first().map(|(_, response)| response.layer_id)
                        && let Some((id, before)) = menu_drop(ui, &placed, grid, &|id| crate::toolbar_custom::group_index(&tab, panel, id), layer)
                    {
                        menu_move = Some((*panel, id, before));
                    }
                }
                if open && let Some(picked) = output.picked {
                    let rect = output.rows.iter().find(|(item, _)| item.id == picked.id).map(|(_, row)| row.rect);
                    dispatch_ribbon_menu(app, ui, &picked, rect);
                }
                if open && output.close && !ribbon::dragging(ui.ctx()) {
                    ui.ctx().data_mut(|data| data.remove::<egui::Id>(egui::Id::unique("sc_panel_open")));
                }
            }
        }

        // Resolve persistent paint only after large buttons, dropdowns and overflow have
        // dispatched their actions. No already-painted old analysis can survive replacement.
        paint_persistent_ribbon(app, ui, persistent_paints, &tab, "ribbon");

        if follow_panel_hover {
            let ribbon = Rect::from_min_max(pos2(ribbon_left, r.top()), r.max);
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let changed = ui.ctx().data_mut(|d| {
                let key = egui::Id::unique("sc_panel_open");
                let Some(open) = d.get_temp::<egui::Id>(key) else { return false };
                let menu = open_panel_menu.filter(|(id, _)| *id == open).map(|(_, rect)| rect);
                let stays_open = open_panel_pointer_inside.is_some_and(|(id, inside)| id == open && inside)
                    || pointer.zip(menu).is_some_and(|(p, menu)| ribbon.expand(t.space_4).contains(p) || menu.expand(t.space_4).contains(p));
                if !stays_open {
                    d.remove::<egui::Id>(key);
                    true
                } else if let Some(hovered) = hovered_panel_menu.filter(|hovered| *hovered != open) {
                    // Change the id after drawing all panels, so only one menu is drawn per pass.
                    d.insert_temp(key, hovered);
                    true
                } else {
                    false
                }
            });
            if changed {
                ui.ctx().request_repaint();
            }
        }

        // Dragging a command: its icon follows the pointer; a toolbar button dragged off the
        // toolbar (or into the open drop-down) shows it will be removed.
        let icon_of = |id: &str| solidcraft_engine::find_command(id).map(|c| c.info(&app.session).icon.to_string());
        if let Some(id) = ribbon::drag_end(ui, r, popup_rect, drop.is_some(), &icon_of, &RIBBON_HANDLES) {
            crate::toolbar_custom::remove(app, &tab, &id);
        }
        if let Some((id, panel, before)) = drop {
            crate::toolbar_custom::reorder(app, &tab, &id, panel, before.as_deref());
        }
        if let Some((panel, id, before)) = menu_move {
            crate::toolbar_custom::move_in_menu(app, &tab, panel, id, before);
        }
        // A right-click closes the drop-down; a row's ⋯ opens its menu over it.
        if let Some((at, id, keep_open)) = menu {
            if !keep_open {
                ui.ctx().data_mut(|d| d.remove::<egui::Id>(egui::Id::unique("sc_panel_open")));
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::ToolbarCommand { id: id.to_string() });
        }
        tab_click
    }
}

/// The quick-access bar (#10223): the commands added from a command's menu, after Save, Undo and
/// Redo, each with its own icon. A click starts the command as its ribbon button does, a
/// right-click and drag use the shared application-bar editor. Each button uses its own
/// [`app_bar::BarOut::quick_slots`] position.
fn quick_access_bar(app: &mut SolveApp, ui: &mut egui::Ui, bar: Rect, slots: &[(usize, f32)], shown: bool) {
    let commands: Vec<_> = app.toolbar_custom.quick_access.iter().filter_map(|id| solidcraft_engine::find_command(id)).collect();
    let mut ids: Vec<_> = slots.iter().filter_map(|&(i, x)| commands.get(i).map(|c| (*c, x))).collect();
    ids.sort_by(|a, b| a.1.total_cmp(&b.1));
    if ids.is_empty() {
        return;
    }
    let mut buttons = Vec::with_capacity(ids.len());
    let mut start = None;
    for (c, x) in &ids {
        let br = Rect::from_center_size(pos2(*x, bar.center().y), vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT));
        let info = c.info(&app.session);
        let customizing = app.toolbar_custom.app_bar_customizing;
        let enabled = customizing || (shown && info.enabled);
        let resp = ui.interact(br, ui.scope_id().with(("quick_access", c.id)), if customizing { Sense::hover() } else { Sense::click_and_drag() });
        let label = app.tr_command(c.id, info.label).to_string();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
        crate::scenario::publish_target(&format!("appbar:quick:{}", c.id), br);
        app_bar::paint_item(
            ui,
            br,
            app_bar::Control::Command { icon: info.icon, enabled },
            &resp,
            app_bar::item_opacity(ui.ctx(), &format!("quick:{}", c.id)),
            &format!("quick:{}", c.id),
        );
        let tip = match crate::keymap::display_for(app, c.id) {
            Some(key) if !key.is_empty() => format!("{label} ({key})"),
            _ => label.clone(),
        };
        let tip = if shown { tip } else { tr!("ui.needs_design", command = &label) };
        if resp.backing_on_hover_text(tip).clicked() && enabled && !customizing {
            start = Some((c.id, br));
        }
        buttons.push((c.id, br));
    }
    let span = buttons.iter().map(|(_, rect)| *rect).reduce(Rect::union).unwrap_or(Rect::NOTHING).expand(1.0);
    crate::scenario::publish_rect("appbar:quick_access", span);
    if let Some((id, br)) = start {
        // The exact pinned command, without replacing its family's remembered ribbon choice.
        if !end_running_tool(app, id) {
            app.start_pinned(id, Some(br));
        }
    }
}

/// The chat panel's compact entry point. State stays in agent_chat; the bar only paints it.
fn assistant_button(app: &mut SolveApp, ui: &mut egui::Ui, at: Rect) {
    let customizing = app.toolbar_custom.app_bar_customizing;
    let resp = ui.interact(at, ui.scope_id().with("assistant_button"), if customizing { Sense::hover() } else { Sense::click_and_drag() });
    crate::scenario::publish_target("titlebar:assistant", at);
    let mark = crate::agent_chat::assistant_mark(app);
    let tip = crate::agent_chat::assistant_tip(app, mark);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &tip));
    // Built once for the mark and the card.
    let overview = crate::agent_chat::tab_status::assistant_overview(app);
    let state = crate::agent_chat::overview::entry_state_of(app, &overview);
    app_bar::paint_item(
        ui,
        at,
        app_bar::Control::Assistant { state, open: app.agent_chat.open },
        &resp,
        app_bar::item_opacity(ui.ctx(), "assistant"),
        "assistant",
    );
    // The overview card replaces the tooltip while it is shown.
    let ctx = ui.ctx().clone();
    let card = crate::agent_chat::overview::show(app, &ctx, at, &resp, customizing, &overview);
    let clicked = if card { resp.clicked() } else { resp.backing_on_hover_text(tip).clicked() };
    if clicked && !customizing {
        crate::agent_chat::toggle(app);
    }
}

/// The button's mark: the shown design's own, or what the other designs' Assistants add to it.
pub(crate) fn assistant_state(app: &SolveApp) -> crate::ui_kit::AssistantEntryState {
    crate::agent_chat::overview::entry_state(app)
}

/// Command `c` as a menu row: its label, shortcut, check mark and hover text.
struct RowData<'a> {
    label: String,
    shortcut: String,
    checked: Option<bool>,
    enabled: bool,
    icon: &'a str,
    tip: Option<String>,
    help: Option<String>,
    hint: bool,
}

impl RowData<'static> {
    #[cfg(test)]
    fn new(app: &SolveApp, c: &'static solidcraft_engine::CommandSpec) -> Self {
        let info = crate::render_workspace::interactive_command_info(app, c);
        let label = app.tr_command(c.id, info.label).to_string();
        let checked = if c.id == "view.shots_strip" {
            command_state(&app.session, &state_overlay(app), c.id).checked
        } else {
            info.state.checked.filter(|_| persistent_available(app, c.id) && app.preferences.persistent_ribbon_pressed)
        };
        let shortcut = crate::keymap::display_starting(app, c.id).unwrap_or_default();
        // A disabled row says why; a documented command also shows its help (#2758).
        let reason = ribbon_disabled_reason(app, c, info.disabled_reason.as_deref().filter(|_| !info.enabled)).map(|reason| app.tr_label(reason));
        let (tip, help, hint) = match persistent_hint(app, c, info.enabled) {
            Some(hint) => (Some(hint), None, true),
            None => (
                crate::command_help::row_tip(c.id, &label, Some(shortcut.as_str()).filter(|k| !k.is_empty()), reason),
                crate::command_help::help(c.id),
                false,
            ),
        };
        RowData { label, shortcut, checked, enabled: can_start(app, &info), icon: info.icon, tip, help, hint }
    }
}

#[cfg(test)]
fn command_items(app: &SolveApp, commands: &[&'static solidcraft_engine::CommandSpec]) -> Vec<ui_kit::Item> {
    commands.iter().map(|command| command_item(app, command, RowData::new(app, command))).collect()
}

fn catalog_item(app: &SolveApp, node: &Node) -> Option<ui_kit::Item> {
    let (a, command) = command_action(node)?;
    if a.availability == Availability::Hidden {
        return None;
    }
    let label = resolve(&a.label);
    let enabled = a.availability == Availability::Enabled;
    let reason = disabled_reason(a);
    let shortcut = a.shortcut.as_deref();
    let hint = persistent_hint(app, command, enabled);
    let tip = hint.clone().or_else(|| crate::command_help::row_tip(command.id, &label, shortcut, reason.as_deref()));
    let data = RowData {
        label,
        shortcut: shortcut.unwrap_or_default().into(),
        checked: a
            .checked
            .filter(|_| command.id == "view.shots_strip" || (persistent_available(app, command.id) && app.preferences.persistent_ribbon_pressed)),
        enabled,
        icon: a.icon.as_ref().map_or("", |i| &i.0),
        tip,
        help: crate::command_help::help(command.id),
        hint: hint.is_some(),
    };
    let mut item = command_item(app, command, data);
    item.params = Some(serde_json::json!({"catalog": node.id}));
    Some(item)
}

fn command_item(app: &SolveApp, command: &solidcraft_engine::CommandSpec, data: RowData<'_>) -> ui_kit::Item {
    let mut item = ui_kit::Item::action(command.id, &data.label, data.icon).key(&data.shortcut).on_if(data.enabled);
    item.checked = data.checked;
    item.tip = match (data.tip, data.help.filter(|_| !data.hint)) {
        (Some(tip), Some(help)) => Some(format!("{tip}\n\n{help}")),
        (tip, help) => tip.or(help),
    };
    item.draggable = true;
    item.widget_id = Some(egui::Id::unique("dropdown_row").with(command.id));
    item.aliases = vec![format!("toolbar:{}", command.id), format!("dropdown:{}", command.id)];
    item.selected = app.sbox.reveal.as_ref().is_some_and(|reveal| reveal.preview && reveal.id == command.id);
    let context = crate::context_menu::items(app, &crate::context_menu::Target::ToolbarCommand { id: command.id.to_owned() });
    let mut more = ui_kit::Item::submenu(
        &format!("command_options:{}", command.id),
        solidcraft_ui_text::tr_label("More: pin, keyboard shortcut, toolbar"),
        "dots",
        context.clone(),
    );
    more.tip = Some(solidcraft_ui_text::tr_label("More: pin, keyboard shortcut, toolbar").to_owned());
    more.aliases.push(format!("dropdown_more:{}", command.id));
    item.secondary = Some(Box::new(more));
    item.context = context;
    item
}

const SKETCH_CHAMFERS: &[&str] = &["sketch.chamfer.equal_distance", "sketch.chamfer.distance_angle", "sketch.chamfer.two_distance"];

/// Menu order and grouping before rows acquire their widgets, tooltips and drag handles.
pub(crate) enum MenuPart {
    Command(&'static solidcraft_engine::CommandSpec),
    Heading(&'static str),
    Separator,
    Family { key: &'static str, label: &'static str, variants: Vec<&'static solidcraft_engine::CommandSpec> },
}

/// Related Model Create commands share flyouts when the full list cannot fit.
const MODEL_CREATE_FAMILIES: &[(&str, &str, &[&str])] = &[
    ("Primitives", "ui.model_create_family_primitives", &["solid.box", "solid.cylinder", "solid.sphere", "solid.cone", "solid.torus", "solid.wedge"]),
    ("Along Path", "ui.model_create_family_along_path", &["solid.coil", "solid.pipe", "solid.revolve", "solid.sweep", "solid.loft"]),
    ("At Face", "ui.model_create_family_at_face", &["plastic.boss", "solid.dome", "solid.emboss", "plastic.rest", "solid.thread"]),
];

/// Match the shared Menu's choice of space below or above the ribbon anchor.
fn model_create_menu_room(screen: Rect, anchor: Rect) -> f32 {
    let below = (screen.bottom() - Tokens::get().space_4 - anchor.bottom().clamp(screen.top(), screen.bottom())).max(0.0);
    let above = anchor.top().clamp(screen.top(), screen.bottom()) - screen.top();
    below.max(above)
}

fn compact_model_create(items: &[ui_kit::Item], room: f32, pinned: &[&str]) -> bool {
    ui_kit::Menu::height(items) > room
        && MODEL_CREATE_FAMILIES.iter().any(|&(_, _, ids)| {
            items.iter().filter(|item| ids.contains(&item.id.as_str()) && !pinned.contains(&item.id.as_str())).take(2).count() == 2
        })
}

fn compact_model_create_items(mut items: Vec<ui_kit::Item>, pinned: &[&str]) -> Vec<ui_kit::Item> {
    // Preserve pinned rows and the saved order within each family. The shared
    // command items (including their drag actions) are retained in each flyout.
    for &(label, message, ids) in MODEL_CREATE_FAMILIES {
        let belongs = |item: &ui_kit::Item| ids.contains(&item.id.as_str()) && !pinned.contains(&item.id.as_str());
        let variants: Vec<_> = items.iter().filter(|item| belongs(item)).cloned().collect();
        if variants.len() < 2 {
            continue;
        }
        let Some(first) = items.iter().position(belongs) else { continue };
        let Some(icon) = variants.first().map(|item| item.icon.clone()) else { continue };
        items.retain(|item| !belongs(item));
        let mut family = ui_kit::Item::submenu(label, solidcraft_ui_text::tr_by_id(message), &icon, variants);
        family.aliases.push(format!("model_create_family:{label}"));
        items.insert(first, family);
    }
    items
}

pub(crate) fn menu_parts(app: &SolveApp, tab: &str, panel: &str, commands: &[&'static solidcraft_engine::CommandSpec]) -> Vec<MenuPart> {
    let variants = |ids: &[&str]| ids.iter().filter_map(|id| commands.iter().find(|c| c.id == *id).copied()).collect::<Vec<_>>();
    let mut items = Vec::new();
    if panel == "SELECT" {
        return items;
    }
    if tab == "SKETCH" && panel == "CREATE" {
        for family in crate::sketch_families::FAMILIES {
            let variants = variants(family.commands);
            if !variants.is_empty() {
                items.push(MenuPart::Family { key: family.label, label: family.label, variants });
            }
        }
        let mut rest = commands.iter().copied().filter(|command| crate::sketch_families::family(command.id).is_none()).peekable();
        if !items.is_empty() && rest.peek().is_some() {
            items.push(MenuPart::Separator);
        }
        items.extend(rest.map(MenuPart::Command));
        return items;
    }
    let grouped = if panel == "CONSTRUCT" && !app.preferences.construct_menu_groups {
        commands.iter().map(|command| (None, *command)).collect()
    } else {
        crate::workspace::grouped_commands(tab, panel, commands)
    };
    let grouped = crate::toolbar_custom::order_grouped(app, tab, panel, grouped);
    let loose = crate::workspace::ungrouped(tab, panel, commands);
    let mut loose_started = false;
    let mut chamfer_shown = false;
    for (heading, command) in grouped {
        if !loose_started && loose.contains(&command.id) {
            if !items.is_empty() {
                items.push(MenuPart::Separator);
            }
            loose_started = true;
        }
        if tab == "SKETCH" && panel == "MODIFY" && SKETCH_CHAMFERS.contains(&command.id) {
            if !chamfer_shown {
                items.push(MenuPart::Family { key: "sketch_chamfer_family", label: "ui.chamfer", variants: variants(SKETCH_CHAMFERS) });
                chamfer_shown = true;
            }
        } else {
            if let Some(heading) = heading {
                items.push(MenuPart::Heading(heading));
            }
            items.push(MenuPart::Command(command));
        }
    }
    items
}

#[cfg(test)]
fn command_menu_items(app: &SolveApp, tab: &str, panel: &str, commands: &[&'static solidcraft_engine::CommandSpec]) -> Vec<ui_kit::Item> {
    if panel == "SELECT" {
        return app.selection_filter_rows(ui_kit::present::selection_filter::Placement::Ribbon);
    }
    let mut items = Vec::new();
    for part in menu_parts(app, tab, panel, commands) {
        match part {
            MenuPart::Command(c) => items.extend(command_items(app, &[c])),
            MenuPart::Heading(label) => items.push(ui_kit::Item::heading(group_heading_text(label))),
            MenuPart::Separator => items.push(ui_kit::Item::sep()),
            MenuPart::Family { key, label, variants } => {
                if let Some(first) = variants.first() {
                    let mut item = ui_kit::Item::submenu(key, group_heading_text(label), first.icon, command_items(app, &variants));
                    item.aliases.push(menu_family_handle(first.id).1);
                    items.push(item);
                }
            }
        }
    }
    if items.is_empty() && !(tab == "SKETCH" && panel == "CREATE") {
        items.push(ui_kit::Item::action("unavailable", solidcraft_ui_text::tr_label("Not available yet"), "").on_if(false));
    }
    items
}

impl Panel<'_> {
    fn menu_items(&self, app: &SolveApp, tab: &str, expanded: bool, visible: &[&str]) -> Vec<ui_kit::Item> {
        if self.panel == "SELECT" {
            return app.selection_filter_rows(ui_kit::present::selection_filter::Placement::Ribbon);
        }
        let sets = children(self.section);
        let sets = if expanded { sets.iter().find(|n| matches!(n.kind, NodeKind::Menu { .. })).map(children).unwrap_or(sets) } else { sets };
        let hide = expanded
            && app.preferences.ribbon_menus_skip_pinned
            && sets
                .iter()
                .flat_map(children)
                .filter(|n| n.hints.priority == Some(Priority::Overflow))
                .filter_map(command_action)
                .any(|(_, c)| !visible.contains(&c.id));
        let mut items = Vec::new();
        let mut heading = None;
        let mut divider = false;
        for set in sets {
            match &set.kind {
                NodeKind::Text { text, .. } => heading = Some(resolve(text)),
                NodeKind::Separator => {
                    divider = !items.is_empty();
                    heading = None;
                }
                NodeKind::ActionSet { purpose, label, children, .. } => {
                    // A promoted split includes its overflow choices here as well.
                    if children.first().is_none_or(|n| n.hints.priority != Some(Priority::Overflow)) {
                        continue;
                    }
                    let mut group: Vec<_> = children
                        .iter()
                        .filter(|n| !hide || command_action(n).is_some_and(|(_, c)| !visible.contains(&c.id)))
                        .filter_map(|n| catalog_item(app, n))
                        .collect();
                    if group.is_empty() {
                        continue;
                    }
                    if divider {
                        items.push(ui_kit::Item::sep());
                        divider = false;
                    }
                    if let Some(title) = heading.take() {
                        items.push(ui_kit::Item::heading(&title));
                    }
                    if matches!(purpose, ActionSetPurpose::Split { .. }) {
                        let Some(first) = group.first() else { continue };
                        let (key, alias) = menu_family_handle(&first.id);
                        let icon = first.icon.clone();
                        let mut item = ui_kit::Item::submenu(key, &label.as_ref().map(resolve).unwrap_or_default(), "", group);
                        item.icon = icon;
                        item.aliases.push(alias);
                        items.push(item);
                    } else {
                        items.append(&mut group);
                    }
                }
                _ => {}
            }
        }
        if items.is_empty() && !(tab == "SKETCH" && self.panel == "CREATE") {
            items.push(ui_kit::Item::action("unavailable", solidcraft_ui_text::tr_label("Not available yet"), "").on_if(false));
        }
        items
    }
}

fn menu_family_handle(command: &str) -> (&'static str, String) {
    crate::sketch_families::family(command)
        .map_or_else(|| ("sketch_chamfer_family", "modify_family:Chamfer".into()), |f| (f.label, format!("create_family:{}", f.label)))
}

fn dispatch_ribbon_menu(app: &mut SolveApp, ui: &egui::Ui, item: &ui_kit::Item, rect: Option<Rect>) {
    if let Some(node) = item.params.as_ref().and_then(|p| p.get("catalog")).and_then(Value::as_str) {
        if item.enabled
            && let Ok(id) = NodeId::new(node)
        {
            app.activate_ribbon_node(ui.ctx(), &id, rect);
        }
    } else {
        dispatch_command_menu(app, item, rect);
    }
}

fn record_command_menu_rows(app: &SolveApp, ui: &egui::Ui, rows: &[(ui_kit::Item, egui::Response)]) -> Vec<(&'static str, Rect)> {
    let mut placed = Vec::new();
    for (item, response) in rows {
        let Some(command) = solidcraft_engine::find_command(&item.id) else { continue };
        if response.drag_started() {
            response.dnd_set_drag_payload(ui_kit::ReorderPayload { id: command.id.to_string(), from_menu: true });
        }
        if ui_kit::Menu::row_is_hot(response) {
            crate::scenario::publish_handle(&format!("dropdown_hot:{}", command.id), response.rect.center());
        }
        if item.selected {
            crate::scenario::publish_rect("ribbon:reveal", response.rect);
            let key = if crate::sketch_families::family(command.id).is_some() {
                crate::keymap::display_for(app, command.id)
            } else {
                Some(item.shortcut.clone()).filter(|k| !k.is_empty())
            };
            reveal_tooltip(app, ui, response.rect, command, (&item.label, key.as_deref()), egui::RectAlign::RIGHT_START);
        }
        placed.push((command.id, response.interact_rect));
    }
    placed
}

fn dispatch_command_menu(app: &mut SolveApp, item: &ui_kit::Item, rect: Option<Rect>) {
    if !item.enabled {
        return;
    }
    if crate::plugin_menu::choose_pin(app, &item.id) {
        return;
    }
    if let Some(id) = item.id.strip_prefix("plugin_ribbon_menu:") {
        crate::plugin_menu::choose(app, id);
        return;
    }
    if let Some(activation) = &item.activation {
        activation.post(&app.ui_runtime.post());
    } else if let Some(command) = solidcraft_engine::find_command(&item.id) {
        RibbonPlace::Menu.activate_at(app, command.id, rect);
    } else {
        crate::context_menu::run_item(app, item, rect.map_or(egui::Pos2::ZERO, |rect| rect.left_bottom()));
    }
}

/// A menu choice remembers a variant. A dedicated pin leaves that choice alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RibbonPlace {
    Button,
    Gallery,
    Menu,
}

impl RibbonPlace {
    fn activate_at(self, app: &mut SolveApp, id: &str, opener: Option<Rect>) {
        if self != Self::Menu && end_running_tool(app, id) {
            return;
        }
        match self {
            Self::Button => app.start_pinned(id, opener),
            Self::Gallery | Self::Menu => app.start_at(id, opener),
        }
    }

    pub(crate) fn activate(self, app: &mut SolveApp, id: &str, node: &NodeId) {
        let opener = app.ribbon_opener(node);
        if opener.is_none() && id == "document.units" && app.viewport.context_menu.is_some() && app.menu.target == crate::context_menu::Target::Units
        {
            crate::context_menu::close(app);
            return;
        }
        self.activate_at(app, id, opener);
    }
}

/// The corner pin of a large-icon drop-down's icon stands for these context actions.
const GRID_PIN: ui_kit::GridPin<'static> = ui_kit::GridPin { pin: "ui.toolbarPin", unpin: "ui.toolbarRemove", handle: "dropdown_pin:" };

/// A command of this drop-down dragged over it (#5080): a marker shows where it would go, before
/// or after the command under the pointer (the nearer side: across in the large-icon grid, up or
/// down in the list), and on release it goes there.
fn menu_drop(
    ui: &egui::Ui,
    placed: &[(&'static str, Rect)],
    grid: bool,
    group_of: &dyn Fn(&str) -> usize,
    layer: egui::LayerId,
) -> Option<(&'static str, Option<&'static str>)> {
    let payload = egui::DragAndDrop::payload::<ui_kit::ReorderPayload<String>>(ui.ctx()).filter(|d| d.from_menu)?;
    let dragged = placed.iter().map(|(id, _)| *id).find(|id| *id == payload.id)?;
    let pointer = ui.ctx().pointer_latest_pos()?;
    let (at, &(target, rect)) = placed.iter().enumerate().find(|(_, (_, r))| r.is_positive() && r.contains(pointer))?;
    let mut after = if grid { pointer.x > rect.center().x } else { pointer.y > rect.center().y };
    let mut at = at;
    let mut rect = rect;
    // A command stays within its group: over another group's command, the marker shows at its
    // own group's nearer end, where the move puts it.
    let own = group_of(dragged);
    if group_of(target) != own {
        let mine: Vec<usize> = placed.iter().enumerate().filter(|(_, (id, _))| group_of(id) == own).map(|(i, _)| i).collect();
        let end = if group_of(target) < own { mine.first().map(|i| (*i, false)) } else { mine.last().map(|i| (*i, true)) };
        let (i, a) = end?;
        (at, after, rect) = (i, a, placed.get(i)?.1);
    }
    let before = if after { placed.get(at + 1).map(|(id, _)| *id) } else { placed.get(at).map(|(id, _)| *id) };
    let t = Tokens::get();
    let painter = ui.ctx().layer_painter(layer);
    let stroke = Stroke::new(2.0, t.accent);
    if grid {
        let x = if after { rect.right() - 1.0 } else { rect.left() + 1.0 };
        painter.line_segment([pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)], stroke);
    } else {
        let y = if after { rect.bottom() - 1.0 } else { rect.top() + 1.0 };
        painter.line_segment([pos2(rect.left() + 4.0, y), pos2(rect.right() - 4.0, y)], stroke);
    }
    crate::scenario::publish_handle("menu_drop_marker", pos2(if grid { rect.center().x } else { rect.left() }, rect.center().y));
    if !ui.input(|i| i.pointer.any_released()) {
        return None;
    }
    egui::DragAndDrop::take_payload::<ui_kit::ReorderPayload<String>>(ui.ctx())?;
    Some((dragged, before))
}

/// Registry parameter syntax is not a user-facing description. Reuse existing catalog prose
/// where present; other commands intentionally show only their name and registered shortcut.
/// The command's icon in a ribbon tooltip.
const TOOLTIP_ICON: f32 = 32.0;

/// Source label (or message ID) for the disabled ribbon tooltip.
pub(crate) fn ribbon_disabled_reason<'a>(app: &SolveApp, command: &solidcraft_engine::CommandSpec, disabled: Option<&'a str>) -> Option<&'a str> {
    if crate::drawing_workspace::active(app) && command.planned.is_some() {
        coming_soon(app, command).then_some("ui.drawing_ribbon.planned")
    } else {
        disabled
    }
}

/// A plugin command's tooltip, laid out as a built-in command's: its icon and name, then its
/// description (left out with the tool descriptions, Preferences › Layout › Tooltips). A button
/// without a description (a group's) keeps its name alone.
fn plugin_tooltip(app: &SolveApp, response: egui::Response, button: &crate::plugin_menu::RibbonButton) -> egui::Response {
    let Some(description) = button.description.as_deref().filter(|_| app.preferences.ribbon_help) else {
        return response.backing_on_hover_text(&button.name);
    };
    response.backing_on_hover_ui(|ui| {
        let t = Tokens::get();
        let name_width = ui.painter().layout_no_wrap(button.name.clone(), crate::ui_kit::type_face::semibold(t.font_heading), t.text).size().x;
        ui.set_width(280.0_f32.max(TOOLTIP_ICON + 8.0 + name_width + 12.0));
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(vec2(TOOLTIP_ICON, TOOLTIP_ICON), Sense::hover());
            crate::icons::paint_icon(ui.painter(), icon, &button.icon, 1.0);
            ui.add_space(4.0);
            let (rect, _) = ui.allocate_exact_size(vec2(name_width, 20.0), Sense::hover());
            ribbon::text(ui, rect.center(), &button.name, t.font_heading, t.text, true);
        });
        ui.add(egui::Label::new(description).wrap());
    })
}

fn ribbon_tooltip(app: &SolveApp, response: egui::Response, command: &solidcraft_engine::CommandSpec, disabled: Option<&str>) -> egui::Response {
    let reason = ribbon_disabled_reason(app, command, disabled).map(|s| app.tr_label(s));
    let enabled = disabled.is_none() && command.info(&app.session).enabled;
    command_tooltip(
        app,
        response,
        command,
        ribbon_command_name(app, command),
        crate::keymap::display_for(app, command.id).as_deref(),
        reason,
        enabled,
    )
}

fn command_tooltip(
    app: &SolveApp,
    response: egui::Response,
    command: &solidcraft_engine::CommandSpec,
    name: &str,
    shortcut: Option<&str>,
    reason: Option<&str>,
    enabled: bool,
) -> egui::Response {
    if let Some(hint) = persistent_hint(app, command, enabled && response.enabled()) {
        return response.backing_on_hover_text(hint);
    }
    response.backing_on_hover_ui(|ui| {
        let t = Tokens::get();
        let name_width = ui
            .painter()
            .layout_no_wrap(name.to_string(), crate::ui_kit::type_face::semibold(solidcraft_theme::Tokens::get().font_heading), t.text)
            .size()
            .x;
        let key_width = shortcut
            .map(|key| {
                ui.painter().layout_no_wrap(key.to_string(), FontId::monospace(solidcraft_theme::Tokens::get().font_body), t.text_dim).size().x + 24.0
            })
            .unwrap_or(0.0);
        ui.set_width(280.0_f32.max(TOOLTIP_ICON + 8.0 + name_width + key_width + 12.0));
        ui.horizontal(|ui| {
            // The command's icon at full size, also for the small gallery cells.
            let (icon, _) = ui.allocate_exact_size(vec2(TOOLTIP_ICON, TOOLTIP_ICON), Sense::hover());
            crate::icons::paint_icon(ui.painter(), icon, command.icon, 1.0);
            ui.add_space(4.0);
            let (rect, _) = ui.allocate_exact_size(vec2(name_width, 20.0), Sense::hover());
            ribbon::text(ui, rect.center(), name, t.font_heading, t.text, true);
            if let Some(key) = shortcut {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    crate::ui_kit::Container::show_backing(
                        ui,
                        egui::Frame::NONE
                            .fill(t.panel_header)
                            .stroke(t.tertiary_border(t.border))
                            .corner_radius(t.radius_sm.saturating_sub(1))
                            .inner_margin(egui::Margin::symmetric(5, 1)),
                        |ui| {
                            ui.label(egui::RichText::new(key).monospace().color(t.text_dim));
                        },
                    );
                });
            }
        });
        let description = match command.id {
            "render.scene" => Some(tr!(app, "render.preview_help")),
            "render.start" => Some(tr!(app, "render.image_help")),
            // Sending again replaces the file the slicer has open.
            "file.send_to_slicer" => Some(tr!(app, "ui.slicer_resend_hint")),
            "render.preset.resolve" | "render.preset.apply" => Some(tr!(app, "render.ribbon_studios_help")),
            "render.library.appearance.apply" | "render.library.surface.bind" => Some(tr!(app, "render.ribbon_materials_help")),
            "render.library.studio.prepare" | "render.library.studio.apply" => Some(tr!(app, "render.ribbon_lights_help")),
            "render.library.environment.apply" | "render.stage.backdrop" => Some(tr!(app, "render.ribbon_environment_help")),
            "render.preflight" => Some(tr!(app, "render.ribbon_check_help")),
            "render.export" => Some(tr!(app, "render.output_format_status")),
            _ => None,
        };
        // The tool descriptions can be left out (Preferences › Layout › Tooltips).
        let help = app.preferences.ribbon_help;
        if let Some(description) = description.filter(|_| help) {
            ui.add(egui::Label::new(description).wrap());
        }
        // The tool's own help, when it has one (#2758).
        if let Some(help) = crate::command_help::help(command.id).filter(|_| help) {
            ui.add(egui::Label::new(egui::RichText::new(help).color(t.text_dim)).wrap());
            crate::command_help::illustration(ui, command.id);
        }
        if let Some(reason) = reason {
            ui.add(egui::Label::new(egui::RichText::new(reason).color(t.text_dim)).wrap());
        }
    })
}

/// A revealed command's tooltip, open without the pointer on it (#7287).
fn reveal_tooltip(
    app: &SolveApp,
    ui: &egui::Ui,
    rect: Rect,
    command: &solidcraft_engine::CommandSpec,
    (label, key): (&str, Option<&str>),
    align: egui::RectAlign,
) {
    let mut tip = egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique(("ribbon_reveal", command.id)), rect);
    tip.popup = tip.popup.align(align);
    // The same text as a drop-down row's own tooltip: name and shortcut, its help, and why it is
    // disabled when it is.
    let info = crate::render_workspace::interactive_command_info(app, command);
    let shortcut = key.map(|k| format!("  ({k})")).unwrap_or_default();
    let help = crate::command_help::help(command.id);
    if let Some(shown) = crate::ui_kit::Container::show_tooltip(egui::Id::unique(("ribbon_reveal", command.id)), tip, |ui| {
        ui.set_max_width(300.0);
        ui.label(egui::RichText::new(format!("{label}{shortcut}")).strong());
        if let Some(help) = help {
            ui.add_space(2.0);
            ui.label(egui::RichText::new(help).weak());
        }
        if let Some(reason) = info.disabled_reason.as_deref() {
            ui.label(egui::RichText::new(reason).weak());
        }
    }) {
        crate::scenario::publish_rect("ribbon:reveal_tooltip", shown.response.rect);
    }
}

/// A group heading's text: its name in the interface language, as written.
pub(crate) fn group_heading_text(label: &str) -> &str {
    if label.starts_with("ui.") { solidcraft_ui_text::tr_by_id(label) } else { solidcraft_ui_text::tr_label(label) }
}

/// Menu placements for the buttons the host has room to show. The catalog describes
/// the full-size row. A narrower host can place additional pins in overflow.
pub(crate) fn panel_menu_commands(
    app: &SolveApp,
    commands: &[&'static solidcraft_engine::CommandSpec],
    pins: &[&'static solidcraft_engine::CommandSpec],
    visible: &[&str],
    trimmed: bool,
) -> Vec<&'static solidcraft_engine::CommandSpec> {
    let menu = if trimmed { menu_commands(commands, pins) } else { commands.to_vec() };
    if app.preferences.ribbon_menus_skip_pinned { skip_on_ribbon(menu, visible) } else { menu }
}

/// A drop-down's commands without those the ribbon shows as buttons (`ribbon_menus_skip_pinned`),
/// unless that leaves none.
fn skip_on_ribbon(cmds: Vec<&'static solidcraft_engine::CommandSpec>, on_ribbon: &[&str]) -> Vec<&'static solidcraft_engine::CommandSpec> {
    let rest: Vec<_> = cmds.iter().copied().filter(|c| !on_ribbon.contains(&c.id)).collect();
    if rest.is_empty() { cmds } else { rest }
}

#[cfg(test)]
fn sketch_create_menu(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    commands: &[&'static solidcraft_engine::CommandSpec],
    _width: f32,
    _menu: &mut Option<(egui::Pos2, &'static str, bool)>,
    _toggle: &mut Option<&'static str>,
) {
    let items = command_menu_items(app, "SKETCH", "CREATE", commands);
    let output = ui_kit::Menu::items(ui, ui.scope_id().with("sketch_create_menu"), &items, false);
    if let Some(item) = output.picked {
        dispatch_command_menu(app, &item, None);
    }
}

#[cfg(test)]
pub(crate) fn selection_filter(app: &mut SolveApp, ui: &mut egui::Ui) {
    let output = ui_kit::Menu::items(
        ui,
        ui.scope_id().with("selection_filter"),
        &app.selection_filter_rows(ui_kit::present::selection_filter::Placement::Ribbon),
        false,
    );
    if let Some(item) = output.picked {
        dispatch_command_menu(app, &item, None);
    }
}

/// Ends the active sketch tool or dialog when `id` is its command, as `Esc` does, else closes the
/// window `id` opened ([`OPEN_WINDOWS`]) as its close button does. Returns whether anything was
/// closed.
pub(crate) fn end_running_command(app: &mut SolveApp, id: &str) -> bool {
    if persistent_available(app, id) {
        return false;
    }
    let runs = crate::sketch3d::tool_command(app, id);
    if app.tool.as_ref().is_some_and(|t| t.cmd == runs) {
        crate::dim_view::cancel();
        app.tool = None;
        return true;
    }
    if app.dialog.as_ref().and_then(|d| d.command()) == Some(id) {
        crate::dialogs::cancel(app);
        return true;
    }
    if let Some(window) = open_window(app, id) {
        (window.close)(app);
        return true;
    }
    false
}

/// A click on the lit button of the tool, dialog or window that is open ends it, as a toggle
/// does, so clicks in the view select again (#10151). With Preferences › Sketch "Clicking the
/// running tool's button ends it" off, the click starts the command again, as it did before.
/// Returns whether it was ended. A persistent analysis button already turns its analysis off its
/// own way.
fn end_running_tool(app: &mut SolveApp, id: &str) -> bool {
    app.preferences.ribbon_click_ends_tool && end_running_command(app, id)
}

/// Two Esc presses within this many seconds finish the open sketch.
pub const ESCAPE_TWICE_S: f64 = 0.4;

/// Whether `cancel_unfinished` has something to cancel.
pub(crate) fn unfinished(app: &SolveApp) -> bool {
    app.tool.is_some()
        || crate::select_other::is_open(app)
        || app.menu.joint_move_warning.is_some()
        || app.viewport.joint_handles.is_some()
        || app.viewport.text_drag.is_some()
        || crate::occurrence_drag::active(app)
        || crate::occurrence_rotate::active(app)
        || crate::joint_drag::cancellable(app)
        || app.tree.canvas_panel.as_ref().is_some_and(|p| p.edit_drag.is_some())
}

/// Close Review, or else Bill of Materials, for an Escape with nothing left to cancel or deselect
/// (#39156). One window a press, Review first: it is drawn over the report. A pin being written or
/// placed is Review's own to cancel.
fn close_report_window(app: &mut SolveApp) -> bool {
    if app.review.open {
        // Its own Escape: the report under it stays for the next press.
        if app.review.draft.is_some() || app.review.placing {
            return false;
        }
        crate::review_pins::set_open(app, Some(false));
        return true;
    }
    if crate::bom_panel::available(app) {
        app.bom = None;
        return true;
    }
    false
}

/// Cancels what one Esc cancels before it reaches the dialog, the selection or the sketch:
/// a drag, the Select Other list, or the active tool's points and then the tool. The view's
/// corner Cancel (#6709) takes this step first too. Returns whether anything was cancelled.
pub(crate) fn cancel_unfinished(app: &mut SolveApp) -> bool {
    if crate::joint_handles::cancel(app)
        || crate::sketch_text_move::cancel_drag(app)
        || crate::occurrence_drag::cancel(app)
        || crate::occurrence_rotate::cancel(app)
        || crate::joint_drag::cancel(app)
        || crate::browser_canvas::cancel_drag(app)
        // While an apply computes, Esc ends that instead (#14205).
        || (app.applying.is_none() && app.dialog.as_mut().is_some_and(crate::dialog_drag_undo::cancel_pull))
    {
        return true;
    }
    if app.viewport.ink_move.take().is_some() {
        return true;
    }
    if crate::select_other::is_open(app) {
        crate::select_other::close(app);
    } else if crate::snap_cycle::release(app) {
        // The tool goes on, with the snap it finds itself.
    } else if !app.preferences.escape_closes_analyses && app.tool.as_ref().is_some_and(|t| t.cmd == "inspect.curvature_comb") {
        // Escape puts the comb tool down and keeps its combs on; a right click or the button
        // still turns them off. `escape_closes_analyses` brings back Escape turning them off.
        app.tool = None;
    } else if app.tool.is_some() {
        crate::tools::finish(app);
    } else {
        return false;
    }
    true
}

/// The Sketch Palette's Done button: what Esc does, repeated until the tool is down, so one press keeps what
/// was drawn (a Line chain, a spline) and leaves the tool, where Esc takes two in the Line tool.
pub(crate) fn finish_tool(app: &mut SolveApp) {
    crate::snap_cycle::release(app);
    // Bounded: a tool that keeps itself after Esc must not hang the frame.
    for _ in 0..4 {
        if app.tool.is_none() || !cancel_unfinished(app) {
            break;
        }
    }
}

/// Global keyboard shortcuts (when no text field has focus).
pub fn shortcuts(app: &mut SolveApp, ctx: &egui::Context) {
    if crate::save_typed::step(app, ctx) {
        return;
    }
    let sketch = (app.session.active_sketch, app.session.active_sheet_sketch.as_ref().map(|entry| (entry.drawing, entry.sketch)));
    let held = if !crate::workspace::tool_receives_input(app) { app.tool.take() } else { None };
    // The Text tool that waits with its dialog after Apply ends with it: not put back once Esc
    // closed the dialog.
    let waiting = crate::sketch_text::waiting(app);
    crate::keymap::drop_stale_first(app, ctx);
    // Asked before anything takes the key away.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    shortcuts_focused(app, ctx);
    // An Escape that closed something else ends the wait for a second key too.
    if escape {
        crate::keymap::take_first_from_before(app, ctx);
    }
    // So does another window that takes the keyboard in the frame of the first key itself.
    if ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false)))) {
        crate::keymap::take_first(app);
    }
    if let Some(tool) = held
        && (!waiting || crate::sketch_text::waiting(app))
        && (app.session.active_sketch, app.session.active_sheet_sketch.as_ref().map(|entry| (entry.drawing, entry.sketch))) == sketch
        && app.tool.is_none()
    {
        app.tool = Some(tool);
    }
}

fn shortcuts_focused(app: &mut SolveApp, ctx: &egui::Context) {
    if ui_kit::Menu::any_open(ctx) {
        // Contextual keys still act on the menu's target; other global commands stay blocked.
        if app.viewport.context_menu.is_some() && !ctx.text_edit_focused() {
            // AltGr on Windows is Ctrl+Alt here too (#23867); the event is consumed as egui sent it.
            let presses = ctx.input(|input| crate::keymap::chord_keys(input).into_iter().filter(|c| c.pressed).collect::<Vec<_>>());
            let mut ran = Vec::new();
            for (index, press) in presses.into_iter().enumerate() {
                let (key, modifiers) = (press.key, press.modifiers);
                let chord = crate::keymap::key_name(key, modifiers);
                // Availability comes from the contextual row, not the unrelated selection.
                let visibility =
                    crate::keymap::commands_for(app, &chord).iter().any(|id| matches!(*id, "ui.toggle_visibility" | "browser.visibility"))
                        || (matches!(chord.as_str(), "Shift+V" | "Alt+V" | "Alt+Shift+V")
                            && crate::keymap::effective(app, "ui.toggle_visibility").as_deref() == Some("V")
                            && crate::keymap::commands_for(app, &chord).is_empty());
                let tag = if !app.embedded && key == egui::Key::F2 && modifiers == egui::Modifiers::NONE {
                    Some("F2")
                } else if visibility {
                    Some("V")
                } else {
                    None
                };
                if let Some(tag) = tag
                    && crate::context_menu::press_shortcut(app, tag)
                {
                    ctx.input_mut(|input| input.consume_key(press.raw, key));
                    ran.push(index);
                }
            }
            drop_shortcut_events(ctx, &ran, &[]);
        }
        app.last_escape = None;
        app.viewport.key_hold = None;
        return;
    }
    // A modal card such as "Save changes?" has the keyboard: its arrows, Enter and Escape, and its
    // buttons' first letters when that preference is on. No shortcut reaches the design behind it,
    // and none takes a letter's text the card answers to (S was Search Commands, not Save).
    if ui_kit::Container::modal_input_blocked(ctx) {
        // The click or Escape that answers the card still ends the Browser's folder target.
        crate::browser::update_folder_pick(app, ctx);
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            app.escape_owner = Some(crate::EscapeOwner::Overlay);
        }
        app.last_escape = None;
        app.viewport.key_hold = None;
        return;
    }
    if crate::view_window_drag::keyboard_active(app, ctx) {
        return;
    }
    if app.sketch_notices.focus_shortcut(ctx, app.session.uid, app.view_windows.current_window()) {
        return;
    }
    crate::sketch3d::follow_view(app);
    crate::sketch3d::tab_shortcut(app, ctx);
    // Insert Design's options panel and configuration picker, the question about a network server, an
    // open Search commands box, and the card of an export that quitting waits for (`cad_ui`) handle
    // Escape before clean view.
    if crate::view_windows::is_clean(app)
        && !app.ui.palette_open
        && !(app.quit_waits_for_export() && app.file_load.card_shown)
        && app.insert_design_options.is_none()
        && app.network_prompt.is_none()
        && !matches!(app.dialog.as_ref().map(|dialog| &dialog.kind), Some(crate::dialogs::Kind::InsertDesign(_)))
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        let window = app.view_windows.current_window();
        drop(app.run("tab.window.clean", json!({"window": window, "on": false})));
        return;
    }
    crate::viewport_status::reconcile(app, ctx);
    crate::browser::update_folder_pick(app, ctx);
    let chat_owner = crate::agent_chat::owns_keyboard_input(app, ctx);
    if design_shown(app) && !chat_owner && !crate::drawing_workspace::active(app) {
        crate::navigation::step_key_hold(app, ctx);
    } else {
        app.viewport.key_hold = None;
    }
    if app.file_load_holds() {
        return;
    }
    if crate::viewport_status::enabled(app)
        && (app.esc_handled || app.escape_owner.is_some())
        && ctx.input(|input| input.key_pressed(egui::Key::Escape))
    {
        return;
    }
    // The Keyboard Shortcuts window is waiting for a key: it is not a shortcut.
    if crate::keymap::capturing(app) {
        // Parameters is drawn before Preferences; do not let its footer see this Escape.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            crate::keymap::stop_capture(app);
            app.esc_handled = true;
        }
        return;
    }
    // These owners render after global shortcuts. Leave their Escape available to the
    // normal window/palette handler, but retain ownership if egui repeats the layout.
    if ctx.input(|input| input.key_pressed(egui::Key::Escape))
        && (app.prefs_window.shell.open || app.keymap.open || app.ui.palette_open || ctx.memory(|memory| memory.top_modal_layer().is_some()))
    {
        app.escape_owner = Some(crate::EscapeOwner::Overlay);
        if crate::viewport_status::enabled(app) {
            app.last_escape = None;
            return;
        }
    }
    if crate::params_dialog::cancel_on_escape(app, ctx) {
        return;
    }
    if crate::weld_import::cancel_on_escape(app, ctx) || crate::revision_dialog::cancel_on_escape(app, ctx) {
        return;
    }
    if crate::view_tiles::cancel_placement_on_escape(app, ctx) {
        app.esc_handled = true;
        app.last_escape = None;
        return;
    }
    // A dimension value that is taking the keyboard: letters belong to it (a parameter name
    // starting with L or D), even on the frame before its field holds the focus.
    let popup_owner = egui::Popup::is_any_open(ctx)
        || ui_kit::Menu::any_open(ctx)
        || crate::dialogs_save_mesh::popup_open(ctx)
        || crate::opacity_menu::asking(app)
        || crate::hole_presets::name_prompt_open(app.dialog.as_ref())
        || crate::dialogs_weld::presets::name_prompt_open(app.dialog.as_ref())
        || crate::personal_sheet_rules::name_prompt_open(app.dialog.as_ref())
        || crate::dialogs_fabrication_rules::is_open(ctx, app.dialog.as_ref())
        || crate::thread_sizes::name_prompt_open(app.dialog.as_ref());
    // An inline editor, or a cell edit in a drawing table's window, owns the keyboard. egui takes
    // the focus from a field when Esc arrives, so the grid's own edit is asked, not the focus.
    let inline_editor = crate::dim_view::editing() || crate::drawing_workspace::table_window::editing(app, ctx);
    if !popup_owner
        && app.viewport_status.open_key.is_some()
        && crate::ui_kit::details_field_owned_escape(ctx)
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        app.esc_handled = true;
        app.escape_owner = Some(crate::EscapeOwner::Overlay);
        return;
    }
    // Select Other is above the underlying editor and has first refusal, and so is the pen wheel.
    if crate::pen_wheel::is_open(app) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        crate::context_menu::close(app);
        app.esc_handled = true;
        app.escape_owner = Some(crate::EscapeOwner::Overlay);
        app.last_escape = None;
        return;
    }
    if crate::select_other::is_open(app) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        crate::select_other::close(app);
        app.esc_handled = true;
        app.escape_owner = Some(crate::EscapeOwner::Overlay);
        app.last_escape = None;
        return;
    }
    // Undo and Redo take back an open dialog's last handle drag first, also with the keyboard
    // in that dialog's value box (#22838).
    if !popup_owner && !inline_editor && !chat_owner && crate::dialog_drag_undo::keys(app, ctx) {
        return;
    }
    // Dialog Apply's and Dialog OK's own keys too: a click in the view leaves the keyboard there (#24180).
    if !popup_owner && !inline_editor && !chat_owner && crate::dialogs::confirm_by_key(app, ctx) {
        return;
    }
    // The Browser search is a view filter, not a design editor, and an unlocked sketch dimension
    // box shows a live preview value with no local text edits yet. Undo and Redo must reach the
    // design even while one of those fields has the keyboard (#24744, #26206).
    if !popup_owner
        && !inline_editor
        && !chat_owner
        && !app.embedded
        && app.dialog.is_none()
        && !app.ui.palette_open
        && !app.prefs_window.shell.open
        && ctx.memory(|m| m.top_modal_layer().is_none())
        && design_shown(app)
        && !crate::drawing_workspace::active(app)
        && !crate::render_workspace::active(app)
        && (crate::browser_search::field_focused(ctx) || crate::sketch_dims::unlocked_box_focused(app, ctx))
    {
        let presses = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect::<Vec<_>>());
        let mut handled = Vec::new();
        for press in presses {
            // Leave ordinary typing and AltGr input in the filter.
            if !press.raw.command || press.raw.alt {
                continue;
            }
            let key = crate::keymap::key_name(press.key, press.raw);
            let commands = crate::keymap::commands_for(app, &key);
            if let Some(id) = ["edit.undo", "edit.redo"].into_iter().find(|id| commands.contains(id)) {
                app.undo_or_redo(id);
                handled.push((press.key, press.raw));
            }
        }
        // `]` and `[` step the drawing snap while the box shows the cursor's value, and so does a
        // key given to Switch Line and Arc. In a box with a typed value they are typing, as a key
        // that can start a value (a letter, a digit, a decimal point) always is, whatever it is
        // bound to.
        if crate::sketch_dims::unlocked_box_focused(app, ctx) {
            let keys: Vec<_> = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect());
            let mut ran = Vec::new();
            for (index, press) in keys.iter().enumerate() {
                let key = crate::keymap::key_name(press.key, press.modifiers);
                let plain = key.trim_start_matches("Shift+");
                let types = plain.len() == 1 || matches!(plain, "Period" | "Comma" | "Minus");
                let commands = crate::keymap::commands_for(app, &key);
                let here = ["sketch.line.segment_kind", "sketch.snap.next", "sketch.snap.previous", crate::snap_cycle::HOLD];
                if let Some(id) = here.into_iter().find(|id| !types && commands.contains(id)) {
                    // Held down, the switch happens once; the snap steps on.
                    if id == crate::snap_cycle::HOLD {
                        crate::snap_cycle::press(app, &key, press.repeat);
                    } else if id != "sketch.line.segment_kind" || !press.repeat {
                        drop(app.run(id, json!({})));
                    }
                    ran.push(index);
                }
            }
            drop_shortcut_events(ctx, &ran, &ran);
        }
        if !handled.is_empty() {
            let keep = |event: &egui::Event| !matches!(event, egui::Event::Key {key, modifiers, ..} if handled.contains(&(*key, *modifiers)));
            ctx.input_mut(|input| {
                input.events.retain(keep);
                input.raw.events.retain(keep);
            });
            return;
        }
    }
    // Search commands open in another window takes only Escape here, which closes it: S moves it to
    // this window (#36860).
    let search_has_key = crate::shortcut_box::open_here(app) || (app.ui.palette_open && ctx.input(|input| input.key_pressed(egui::Key::Escape)));
    if popup_owner
        || inline_editor
        || chat_owner
        || crate::ui_kit::text_edit_owned_escape(ctx)
        || (crate::viewport_status::enabled(app) && search_has_key)
        || (ctx.egui_wants_keyboard_input() && !(crate::viewport_status::enabled(app) && app.viewport_status.owns_focus(ctx)))
    {
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            let owner = if app.dialog.is_some() && !popup_owner && !inline_editor { crate::EscapeOwner::Dialog } else { crate::EscapeOwner::Overlay };
            // Reserve first refusal without claiming that cancellation already occurred.
            // A dialog's own late handler must still be able to cancel its focused field.
            app.escape_owner.get_or_insert(owner);
            if crate::viewport_status::enabled(app) {
                app.last_escape = None;
            }
        }
        // No box has a use of its own for Save's keys (#42084). A menu or a popup over the design
        // is answered first, as for the other shortcuts.
        if !popup_owner {
            crate::save_typed::key(app, ctx);
        }
        return;
    }
    // A theme pasted on the Interface page is a theme, not copied components (#8226).
    crate::prefs::take_theme_paste(app, ctx);
    // Home hides the design: only New, Open and Preferences work there.
    // Model shortcuts must not silently edit the source design behind a drawing. An open
    // drawing takes the shared selection keys (Escape, Delete, Select All) on its own objects,
    // and undo and redo step through that drawing's own history only, so Ctrl+Z and Ctrl+Y pass.
    // Explicit source editors retain their existing shortcuts while open.
    let drawing = drawing_keys(app);
    let shown = design_shown(app) && !drawing;
    let drawing_history = drawing && design_shown(app) && app.session.open_drawing.is_some();
    let clipboard_resets = if shown && !app.embedded {
        crate::edit_clipboard::handle(app, ctx)
    } else {
        crate::edit_clipboard::flush(app, ctx);
        Vec::new()
    };
    let mut next_reset = 0usize;
    // A quick chord can press and release all modifiers in one frame. Dispatch each key
    // with its own modifiers, not the final frame state (an unbound Ctrl+Shift+A is not A).
    // AltGr+T on Windows is Ctrl+Alt+T, not T (#23867). Read after clipboard handlers drop
    // their own events so `drop_shortcut_events` indices stay aligned with `i.events`.
    let keys: Vec<_> =
        ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).map(|c| (c.key, c.repeat, c.modifiers)).collect());
    // The keys that ran a command: the character each one typed is dropped below.
    let mut ran = Vec::new();
    let mut consumed = Vec::new();
    let key_count = keys.len();
    for (index, (k, repeat, mods)) in keys.into_iter().enumerate() {
        while clipboard_resets.get(next_reset) == Some(&index) {
            // Copy, Cut and Paste end the wait for a second key as any other key does.
            crate::keymap::take_first(app);
            app.last_escape = None;
            next_reset += 1;
        }
        use egui::Key;
        // The view-only embed: Escape as everywhere, any other key only for looking.
        if app.embedded && k != Key::Escape {
            app.last_escape = None;
            // The Browser, drawn later in the frame, has the keyboard and takes this key.
            if shown && !crate::browser::takes_key(app, ctx, k) && viewer_key(app, ctx, k, repeat, mods) {
                ran.push(index);
            }
            continue;
        }
        let name = crate::keymap::key_name(k, mods);
        // The second key of a two-key shortcut (#12190). Escape only ends the wait; a key that
        // completes no shortcut ends it too, and then does what it does alone.
        if let Some(first) = crate::keymap::waiting_first(app) {
            if crate::keymap::is_modifier(k) {
                continue;
            }
            let both = format!("{first} {name}");
            // A key held down is one press, also once a modifier of its chord is let go.
            if !repeat {
                crate::keymap::take_first(app);
            }
            if repeat || k == Key::Escape || run_two_keys(app, shown, drawing_history, &both) {
                if k == Key::Escape {
                    app.esc_handled = true;
                    app.escape_owner = Some(crate::EscapeOwner::Overlay);
                }
                app.last_escape = None;
                ran.push(index);
                consumed.push(index);
                continue;
            }
        }
        if crate::forms_prototype::take_back_pick_key(app, k, mods) {
            ran.push(index);
            consumed.push(index);
            continue;
        }
        if crate::forms_prototype::shortcut(app, ctx, k, mods) {
            continue;
        }
        if mods.is_none() && crate::forms_prototype::owns_key(app, k) {
            continue;
        }
        if drawing && k == Key::S && !mods.command && !mods.shift && !mods.alt {
            app.start("ui.palette");
            continue;
        }
        // Escape as in the model: the tool or drag under way first, then the selection.
        if drawing && k == Key::Escape {
            // As in a sketch: the first Esc drops the picks of the Dimension, Balloon or Center
            // Line tool, the next leaves it.
            if cancel_unfinished(app)
                || crate::drawing_workspace::clear_picks(app)
                || crate::drawing_workspace::escape_panel(app)
                || crate::drawing_sheet_page::clear_view_selection(app)
            {
                app.esc_handled = true;
            } else if app.session.has_selection() {
                app.esc_handled = true;
                let _ = app.run("select.clear", json!({}));
            }
            continue;
        }
        // Enter places the Dimension tool's dimension where its preview is, as a click there does
        // (#22661), and is the Center Line tool's OK (#19942). A focused button keeps its own Enter:
        // no shortcut runs while a widget has the keyboard (above). Otherwise Enter goes on to the keymap.
        if drawing
            && k == Key::Enter
            && mods.is_none()
            && (crate::drawing_workspace::dimension::place_preview(app) || crate::drawing_workspace::centre_line::apply_by_enter(app))
        {
            continue;
        }
        // Tab takes the model line under a centre annotation the Dimension tool shades, and back (#32487).
        if drawing && k == Key::Tab && mods.is_none() && crate::drawing_workspace::dimension::cycle_pick(app) {
            continue;
        }
        // Delete and Backspace delete the selection through the model's own path.
        if drawing_history && matches!(k, Key::Delete | Key::Backspace) && !mods.command && !mods.alt {
            crate::viewport::delete_selection(app);
            continue;
        }
        // Only Esc pressed twice in a row finishes a sketch: any other key in between resets it.
        if k != Key::Escape {
            app.last_escape = None;
        }
        // The Browser, drawn later in the frame, has the keyboard and takes this key.
        if crate::browser::takes_key(app, ctx, k) {
            continue;
        }
        if !repeat && begins_two_keys(app, shown, drawing_history, &name) {
            crate::keymap::wait_for_second(app, name, ctx.input(|i| i.time));
            ran.push(index);
            consumed.push(index);
            continue;
        }
        if shown
            && (crate::keymap::drag_zoom_key(app, k, mods)
                || crate::navigation::toggle_mode_key(app, ctx, k, mods, repeat)
                || crate::navigation::view_key(app, ctx, k, mods, repeat))
        {
            continue;
        }
        // Alt+1 to Alt+9 show the shown design's first to ninth view (Ctrl+1 to Ctrl+7 keep
        // turning the view).
        if shown
            && mods.alt
            && !mods.command
            && !mods.shift
            && let Some(place) = view_place(k)
        {
            let key = crate::keymap::key_name(k, mods);
            if crate::keymap::commands_for(app, &key).is_empty() {
                drop(app.run("tab.view.activate", json!({"index": place})));
            } else {
                crate::keymap::press(app, &key, repeat);
            }
            continue;
        }
        if mods.command {
            match k {
                // An editing embed's host has its own New, Open, Save, Close and settings.
                Key::N | Key::O | Key::S | Key::W | Key::Comma if app.embed_editor => {}
                // New, Open and Preferences answer Ctrl+N, Ctrl+O and Ctrl+Comma: a Shift chord on
                // those keys that the user bound runs its command, as a bound Ctrl+Shift+W does.
                Key::N | Key::O | Key::Comma
                    if shown && mods.shift && !crate::keymap::commands_for(app, &crate::keymap::key_name(k, mods)).is_empty() =>
                {
                    ran.push(index);
                    crate::keymap::press(app, &crate::keymap::key_name(k, mods), repeat);
                }
                // Not with Alt: Ctrl+Alt+N, also AltGr+N on Windows (#23867), goes to the keymap.
                Key::N if !mods.alt => crate::documents::new_design(app),
                Key::Comma if !mods.alt => crate::prefs::open_at(app, 0),
                Key::O if !mods.alt => app.pick_open_file(),
                // Select All's key (Ctrl+A by default) works on the drawing's sheet, and Print's
                // (Ctrl+P) prints the drawing once per press, after the sheet tools (#32638).
                // Save and Save As keep their own arms below: a drawing's sheet tools take no S chord (#29427); the Home screen handles its own Ctrl+S (home.rs).
                // Ctrl+W on a sheet closes its view, as on the model (#31816): it goes on below,
                // unless its chord is bound to a tool the sheet has.
                _ if !shown
                    && !(matches!(k, Key::S) && design_shown(app))
                    && !(drawing_history && matches!(k, Key::Z | Key::Y))
                    && !(drawing
                        && design_shown(app)
                        && matches!(k, Key::W)
                        && !mods.alt
                        && sheet_tool(app, drawing_history, &crate::keymap::key_name(k, mods)).is_none()) =>
                {
                    let key = crate::keymap::key_name(k, mods);
                    let command = if drawing_history { crate::keymap::command_for(app, &key) } else { None };
                    if command == Some("select.all") {
                        crate::keymap::press(app, &key, repeat);
                    } else if let Some(tool) = sheet_tool(app, drawing_history, &key) {
                        app.start(tool);
                    } else if command == Some("drawing.print") && !repeat {
                        crate::keymap::press(app, &key, repeat);
                    } else if command.is_some_and(crate::drawing_workspace::runs_on_sheet) && command != Some("drawing.print") {
                        // A chord bound to a command the sheet has (Design Properties, Bill of
                        // Materials) runs it, as its button and the command search do there.
                        ran.push(index);
                        crate::keymap::press(app, &key, repeat);
                    }
                }
                // Ctrl+W closes the view shown, and the design with it when that is its only view;
                // Ctrl+Shift+W closes the design shown. A design is closed asking first when it is
                // unsaved; closing the last one shows the start page (#5366).
                Key::W if !mods.alt => {
                    let key = crate::keymap::key_name(k, mods);
                    if mods.shift && !crate::keymap::commands_for(app, &key).is_empty() {
                        crate::keymap::press(app, &key, repeat);
                    } else if !mods.shift && app.docs.views.len() < 2 && app.view_windows.close_current() {
                        continue;
                    } else if mods.shift || app.docs.views.len() < 2 {
                        crate::documents::close(app, app.docs.active, false);
                    } else {
                        drop(app.run("tab.view.close", json!({})));
                    }
                }
                // Undo and Redo run from whatever keys they are bound to (Ctrl+Z, Ctrl+Y and
                // Ctrl+Shift+Z by default, #12902): the exact chord decides, so a rebound or
                // removed key never falls into the other one.
                Key::Z | Key::Y => {
                    let key = crate::keymap::key_name(k, mods);
                    // As below: a bound chord doesn't type, so AltGr+Z's character goes nowhere.
                    if !crate::keymap::commands_for(app, &key).is_empty() {
                        ran.push(index);
                    }
                    if crate::keymap::commands_for(app, &key).contains(&"edit.undo") && crate::tools::undo_spline_point(app) {
                        continue;
                    }
                    match crate::keymap::command_for(app, &key) {
                        Some(id @ ("edit.undo" | "edit.redo")) => app.undo_or_redo(id),
                        _ => crate::keymap::press(app, &key, repeat),
                    }
                }
                // Copy, Cut and Paste, and Paste New with Shift (`edit_clipboard::handle`).
                Key::C | Key::X if !mods.shift && !mods.alt => {}
                Key::V if !mods.alt => {}
                // Ctrl+Shift+S is Save As; Ctrl+S keeps saving over the current file (#6558).
                Key::S if mods.shift && !mods.alt => save_as(app),
                Key::S if !mods.alt => save(app),
                _ => {
                    // A key that ran a command doesn't type: AltGr+Q's `@` goes nowhere (#23867).
                    let key = crate::keymap::key_name(k, mods);
                    if !crate::keymap::commands_for(app, &key).is_empty() {
                        ran.push(index);
                    }
                    crate::keymap::press(app, &key, repeat);
                }
            }
            continue;
        }
        // On a drawing's sheet, a sketch tool's key starts the tool that does its job there: the
        // Dimension key (D by default, or the key it was rebound to) starts Dimension.
        if let Some(tool) = sheet_tool(app, drawing_history, &crate::keymap::key_name(k, mods)) {
            app.start(tool);
            ran.push(index);
            continue;
        }
        // Any other key bound to a command the sheet has (Design Properties, Bill of Materials, a
        // drawing command) runs it there, as its button and the command search do. Model
        // commands stay off the sheet, so they never change the design behind it.
        if drawing_history {
            let key = crate::keymap::key_name(k, mods);
            let command = crate::keymap::command_for(app, &key);
            if command.is_some_and(crate::drawing_workspace::runs_on_sheet) {
                ran.push(index);
                // Held down, a key bound to Print asks once, as its chord does.
                if !(repeat && command == Some("drawing.print")) {
                    crate::keymap::press(app, &key, repeat);
                }
                continue;
            }
        }
        if !shown {
            continue;
        }
        match k {
            Key::Escape => {
                app.esc_handled = true;
                if crate::render_workspace::result_active(app) {
                    crate::keymap::press(app, "Escape", repeat);
                    continue;
                }
                // End navigation before the underlying tool or dialog; sketch double-Escape
                // handling starts with the next press.
                if app.viewport.nav_toggle.take().is_some() | app.viewport.nav.take().is_some() {
                    app.viewport.nav_toggle_at = None;
                    app.last_escape = None;
                    continue;
                }
                if crate::render_workspace::assign::cancel(app) {
                    app.last_escape = None;
                    continue;
                }
                // Two quick presses in a sketch finish it (keeping it, like Finish Sketch);
                // the first one has already cancelled whatever was active. A preference turns
                // this off, so Esc never leaves the sketch (#12069).
                let now = ctx.input(|i| i.time);
                // Annotate and Assemble modes always finish on a quick double press; only the
                // sketch follows the preference (off by default since 2026-12-13).
                let quick_again = app.last_escape.is_some_and(|t| now - t <= ESCAPE_TWICE_S);
                let again = app.preferences.escape_twice_finishes_sketch && quick_again;
                app.last_escape = Some(now);
                // Not while a tool is still out (its first Esc only ended a chain): this press
                // puts it down, and the next quick one finishes.
                if !repeat
                    && app.viewport.ink_move.is_none()
                    && !(crate::viewport_status::enabled(app) && crate::viewport_status::owns_escape(app))
                    && app.tool.is_none()
                    && app.dialog.is_none()
                    && let Some(sketch) = crate::workspace::focused_sketch(app)
                    && (again || (app.preferences.escape_twice_finishes_sketch && crate::brush_3d::editing(app)))
                {
                    app.last_escape = None;
                    // A sketch left blank is taken away instead, in one undo step, so no empty
                    // sketch stays behind.
                    let blank = app.session.doc.sketch(sketch).is_ok_and(crate::sketch_palette::is_blank);
                    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
                    app.finish_sketch();
                    if blank
                        && app.session.active_sketch.is_none()
                        && app.session.doc.feature(sketch).is_some()
                        && app.run("timeline.delete", json!({ "feature": sketch })).is_ok()
                    {
                        start.fold(&mut app.session.undo);
                    }
                    continue;
                }
                // Two quick presses in Annotate mode finish it too, keeping what was done in it.
                if quick_again
                    && !repeat
                    && app.tool.is_none()
                    && app.dialog.is_none()
                    && crate::workspace::focused_sketch(app).is_none()
                    && app.session.annotating()
                {
                    app.last_escape = None;
                    if let Err(why) = app.run("annotation.finish", json!({})) {
                        app.set_status(why, true);
                    }
                    continue;
                }
                // And Assemble mode, as Annotate mode.
                if quick_again
                    && !repeat
                    && app.tool.is_none()
                    && app.dialog.is_none()
                    && crate::workspace::focused_sketch(app).is_none()
                    && app.session.assembling()
                    // A part still being dragged or turned is cancelled first.
                    && !unfinished(app)
                {
                    app.last_escape = None;
                    if let Err(why) = app.run("assemble.finish", json!({})) {
                        app.set_status(why, true);
                    }
                    continue;
                }
                // A dialog that has accumulated places (Move/Copy's point to point "To"): the
                // first Esc empties those lists and keeps the dialog open (#24375), so the
                // places are cancellable instead of the press cancelling something older.
                // While an apply computes, Escape still cancels that operation (#14205).
                if app.applying.is_none() && app.dialog.as_mut().is_some_and(|d| d.cancel_pending_places()) {
                    continue;
                }
                if cancel_unfinished(app) {
                    continue;
                }
                // Only the pick ends: the Properties window that asked for it is drawn later in
                // the frame and closes on Escape too.
                if crate::inertia_about_row::escape(app) {
                    ran.push(index);
                    consumed.push(index);
                    continue;
                }
                if app.dialog.is_some() || app.pending_feature_edit.is_some() {
                    crate::dialogs::escape(app);
                } else if crate::thickness_job::cancel(app) {
                    // A Thickness analysis measuring beside the window stops (T-4815), once
                    // nothing in front takes the press; the bodies it measured stay coloured.
                    app.last_escape = None;
                } else if (crate::viewport_status::enabled(app) && crate::viewport_status::escape(app, repeat))
                    || (!app.session.has_selection() && app.session.active_sketch.is_none() && !repeat && close_report_window(app))
                {
                    app.last_escape = None;
                } else if app.session.has_selection()
                    || app.tree.selected_weld.is_some()
                    || !app.tree.picked_canvases.is_empty()
                    || !app.tree.picked_joints.is_empty()
                    || app.tree.picked_section.is_some()
                    || app.session.active_sketch.is_none()
                {
                    crate::edit_clipboard::drop_cut(app);
                    crate::browser::let_go_of_picks(app);
                    // A weld selected by its bead or its row in the Welds folder lets go too.
                    app.tree.selected_weld = None;
                    app.viewport.edit_dimensions = None;
                    app.viewport.edit_feature = None;
                    let _ = app.run("select.clear", json!({}));
                }
                // A single Esc with nothing left to cancel keeps the sketch open (#1804); a quick
                // second press finishes it (above).
            }
            // The quick menu at the cursor (#5501), unless the person bound the key to a command.
            Key::S if mods.shift && !mods.alt && crate::keymap::commands_for(app, crate::quick_menu::KEY).is_empty() => {
                let at = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(ctx.content_rect().center());
                crate::quick_menu::open(app, at);
            }
            Key::F2 => {
                if !crate::context_menu::press_shortcut(app, "F2") {
                    let at = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(ctx.content_rect().center());
                    crate::context_menu::rename_selection(app, at);
                }
            }
            Key::F6 => app.animate_view("fit"),
            // With Preferences open, Delete belongs to it (a saved layout, #17129), never to the
            // design selection behind it.
            Key::Delete | Key::Backspace if app.prefs_window.shell.open => {}
            Key::Backspace if crate::tools::undo_spline_point(app) => {}
            Key::Delete | Key::Backspace => {
                if !crate::timeline_left::delete_selected_folders(app) {
                    crate::viewport::delete_selection(app);
                }
            }
            _ => {
                let key = crate::keymap::key_name(k, mods);
                if !crate::keymap::commands_for(app, &key).is_empty() {
                    ran.push(index);
                }
                crate::keymap::press(app, &key, repeat);
            }
        }
    }
    if clipboard_resets.get(next_reset).is_some_and(|&at| at >= key_count) {
        crate::keymap::take_first(app);
        app.last_escape = None;
    }
    drop_shortcut_events(ctx, &ran, &consumed);
}

/// A key in the view-only embed: the camera's own keys, else a command that only changes what is
/// shown or selected ([`crate::keymap::command_for`] offers no other there). True when the key ran
/// a command, so the character it typed goes nowhere.
fn viewer_key(app: &mut SolveApp, ctx: &egui::Context, k: egui::Key, repeat: bool, mods: egui::Modifiers) -> bool {
    if crate::keymap::drag_zoom_key(app, k, mods)
        || crate::navigation::toggle_mode_key(app, ctx, k, mods, repeat)
        || crate::navigation::view_key(app, ctx, k, mods, repeat)
    {
        return false;
    }
    if k == egui::Key::F6 && !mods.command {
        app.animate_view("fit");
        return false;
    }
    let key = crate::keymap::key_name(k, mods);
    let runs = crate::keymap::command_for(app, &key).is_some();
    crate::keymap::press(app, &key, repeat);
    runs
}

/// A key that ran a command is not typing: the character it typed goes nowhere. Else the field
/// the command opens could take it later in the frame, as a window drawn after this one does.
/// `ran` counts the frame's key presses from 0, in order.
/// A consumed press likewise cannot trigger a second handler later in the frame (e.g. Enter
/// bound to Undo must not also commit an Insert Point chain). Match the exact event index.
fn drop_shortcut_events(ctx: &egui::Context, ran: &[usize], consumed: &[usize]) {
    if ran.is_empty() {
        return;
    }
    let strip = |events: &mut Vec<egui::Event>| {
        let (mut presses, mut typed_by_shortcut) = (0, false);
        events.retain(|event| match event {
            egui::Event::Key { pressed: true, .. } => {
                typed_by_shortcut = ran.contains(&presses);
                let keep = !consumed.contains(&presses);
                presses += 1;
                keep
            }
            egui::Event::Text(_) if typed_by_shortcut => {
                typed_by_shortcut = false;
                false
            }
            _ => true,
        });
    };
    ctx.input_mut(|input| {
        strip(&mut input.events);
        strip(&mut input.raw.events);
    });
}

/// The place (0 first) of the view a digit key shows: 1 to 9.
fn view_place(key: egui::Key) -> Option<u8> {
    use egui::Key;
    [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9]
        .iter()
        .position(|digit| *digit == key)
        .and_then(|i| u8::try_from(i).ok())
}

#[cfg(test)]
use ui_kit::app_bar_layout::application::GAP as HEADER_SEARCH_GAP;

/// Test measurements feed the actual application spec, never a second set of anchor maths.
#[cfg(test)]
fn header_geometry(width: f32, captions: f32, label: f32, version: f32, layout: HeaderLayout) -> ui_kit::app_bar_layout::Placed {
    use ui_kit::app_bar_layout::{application, layout as place};
    let m = application::Measurements {
        origin: 0.0,
        name: 50.0,
        file: 40.0,
        leading: None,
        actions: vec![false, true, true],
        quick: 0,
        report: label,
        report_icon_only: layout.report == ReportButton::Icon,
        pills: Vec::new(),
        search: (layout.search == SearchPlace::Header).then_some((160.0, app_bar::ITEM_HEIGHT)),
        assistant: true,
        version: (layout.version == VersionPlace::Header).then_some(version),
        offered: None,
        managed: None,
        pixels_per_point: 1.0,
    };
    place(&application::spec(width, 0.0, captions, m))
}

#[cfg(test)]
mod header_report_tests {
    use super::*;

    #[test]
    fn selection_filter_bodies_row_tracks_and_toggles_the_mode() {
        use solidcraft_engine::PickMode;
        let mut app = SolveApp::new(Default::default(), Default::default());
        for (from, to) in [
            (PickMode::Faces, PickMode::Bodies),
            (PickMode::Bodies, PickMode::Faces),
            (PickMode::Features, PickMode::Bodies),
            (PickMode::Components, PickMode::Bodies),
        ] {
            crate::selection_mode::set(&mut app, from);
            let item = app
                .selection_filter_rows(ui_kit::present::selection_filter::Placement::Ribbon)
                .into_iter()
                .find(|item| item.id == "selection_mode:bodies")
                .unwrap();
            assert_eq!(item.checked, Some(from == PickMode::Bodies));
            dispatch_command_menu(&mut app, &item, None);
            app.apply_module_intents(&egui::Context::default());
            assert_eq!(app.ui.pick_mode, to);
        }
    }

    #[test]
    fn selection_filter_ribbon_change_updates_the_navigation_flyout() {
        use crate::ui_intent::{ModuleId, TestHost};
        use ui_kit::present::selection_filter::Placement;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let ribbon_row =
            |app: &SolveApp| command_menu_items(app, "MODEL", "SELECT", &[]).into_iter().find(|row| row.id == "selection_filter:edges").unwrap();
        let ribbon = ribbon_row(&h.app);
        assert_eq!(ribbon.checked, Some(true));
        dispatch_command_menu(&mut h.app, &ribbon, None);
        let mut runtime = std::mem::take(&mut h.app.ui_runtime);
        runtime.visible.insert(ModuleId::new("selection_filter").unwrap());
        let mut host = TestHost::default();
        assert_eq!(runtime.frame(&mut h.app, &mut host).handled, 1);
        runtime.visible.remove("selection_filter");
        h.app.ui_runtime = runtime;

        let flyout = h.app.selection_filter_rows(Placement::Navigation).into_iter().find(|row| row.id == "pick_filters").unwrap();
        let edges = flyout.children.iter().find(|row| row.id == "filter:edges").unwrap();
        assert_eq!(edges.activation, ribbon.activation);
        assert_eq!(edges.checked, Some(false));
        assert_eq!(flyout.shortcut, solidcraft_ui_text::format("navbar.filters_off", &[("count", "1")]));
        h.frames(2);
        for handle in ["nav:slot:selection_mode", "nav:selection:pick_filters", "nav:filter:edges"] {
            h.step(&json!({"click":{"handle":handle}})).unwrap();
        }
        assert_eq!(ribbon_row(&h.app).checked, Some(true));
    }

    #[test]
    fn custom_view_chords_run_before_builtin_view_shortcuts() {
        for (chord, input) in [("Alt+1", json!({"key":"1", "alt":true})), ("Ctrl+Shift+W", json!({"key":"W", "cmd":true, "shift":true}))] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let second = h.app.docs.views.open(solidcraft_views::ViewKind::Model, None, false);
            crate::keymap::bind_at(&mut h.app, "view.grid", None, chord, true).unwrap();
            h.frames(2);
            let grid = h.app.ui.show_grid;
            h.call("ui.key", input);
            h.frames(2);
            assert_eq!(h.app.ui.show_grid, !grid, "{chord} runs its assigned command");
            assert_eq!(h.app.docs.views.active().id, second, "{chord} does not activate or close a view");
            assert!(!h.app.home.open && h.app.docs.closing.is_none(), "{chord} does not close the design");
        }
    }

    #[test]
    fn escape_closes_file_menu_on_home_and_over_a_sketch_without_cancelling_it() {
        for home in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.line", json!({"points":[[0,0],[10,0]]})).unwrap();
            h.app.start("sketch.line");
            h.app.home.open = home;
            h.frames(3);
            let sketch = h.app.session.active_sketch;
            let before = h.app.session.doc.to_json();
            let menu_open = |h: &crate::scenario::Harness| h.ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false));
            h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
            assert!(menu_open(&h));
            h.app.last_escape = Some(h.ctx.input(|i| i.time));
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(!menu_open(&h), "Escape closes File on Home and in the design");
            assert_eq!(h.app.home.open, home);
            assert_eq!(h.app.session.active_sketch, sketch);
            assert!(h.app.tool.is_some(), "closing File must not cancel the sketch tool");
            assert_eq!(h.app.session.doc.to_json(), before);
            assert!(h.app.last_escape.is_none(), "closing File must not arm Finish Sketch");
        }
    }

    #[test]
    fn escape_closes_app_bar_more_without_cancelling_a_sketch_tool() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.start("sketch.line");
        h.call("ui.resize", json!({"width":320,"height":720}));
        h.frames(3);
        let before = (h.app.session.active_sketch, h.app.session.doc.to_json(), h.app.session.selection.clone());
        h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
        let id = egui::Id::unique("sc_appbar_overflow_open");
        assert!(h.ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false)));
        h.app.last_escape = Some(h.ctx.input(|i| i.time));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false)));
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.line"));
        assert_eq!(before, (h.app.session.active_sketch, h.app.session.doc.to_json(), h.app.session.selection.clone()));
        assert!(h.app.last_escape.is_none(), "closing More does not arm Finish Sketch");
    }

    #[test]
    fn escape_closes_file_menu_before_parameters_and_preserves_selection() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.change", json!({"name":"width","expression":"10 mm"})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
        h.step(&json!({"start":"parameters.change"})).unwrap();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.selection.clone());
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        assert!(h.ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false)));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false)));
        assert!(h.app.params.is_some(), "the first Escape belongs to File");
        assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.selection.clone()));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.params.is_none(), "the next Escape still closes Parameters");
        assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.selection.clone()));
    }

    #[test]
    fn native_file_menu_preserves_application_bar_controls() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        for native in [false, true] {
            h.app.native_file_menu = native;
            h.app.integrated_titlebar = native;
            h.frames(3);
            for name in [
                "appbar:file",
                "appbar:save",
                "appbar:undo",
                "appbar:redo",
                "appbar:help",
                "titlebar:preferences",
                "titlebar:assistant",
                "titlebar:report",
            ] {
                assert!(crate::scenario::handle_at(name).is_some(), "native={native}: {name}");
            }
            let tabs = crate::scenario::rect_of("tab:design:0").unwrap();
            let assistant = crate::scenario::rect_of("titlebar:assistant").unwrap();
            assert!(tabs.right() < assistant.left(), "tabs leave room for the right controls");
            let depth = h.app.session.undo.len();
            h.step(&json!({"click":{"handle":"appbar:undo"}})).unwrap();
            assert_eq!(h.app.session.undo.len(), depth - 1);
            h.step(&json!({"click":{"handle":"appbar:redo"}})).unwrap();
            assert_eq!(h.app.session.undo.len(), depth);
            h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
            assert!(h.widget("Save As…").is_some(), "the in-window File menu still opens");
            h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
            assert!(!h.ctx.data(|data| data.get_temp::<bool>(egui::Id::unique("sc_file_menu")).unwrap_or(false)));
            h.step(&json!({"click":{"handle":"appbar:help"}})).unwrap();
            assert!(h.app.help.menu);
            h.step(&json!({"key":"Escape"})).unwrap();
            h.step(&json!({"click":{"handle":"titlebar:assistant"}})).unwrap();
            assert!(h.app.agent_chat.open);
            h.step(&json!({"click":{"handle":"titlebar:assistant"}})).unwrap();
            assert!(!h.app.agent_chat.open);
        }
    }

    #[test]
    fn native_menu_actions_share_undo_and_redo_history() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(!FileAction::Undo.enabled(&h.app));
        assert!(!FileAction::Redo.enabled(&h.app));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let depth = h.app.session.undo.len();
        assert!(FileAction::Undo.enabled(&h.app));
        FileAction::Undo.run(&mut h.app);
        assert_eq!(h.app.session.undo.len(), depth - 1);
        assert!(FileAction::Redo.enabled(&h.app));
        FileAction::Redo.run(&mut h.app);
        assert_eq!(h.app.session.undo.len(), depth);
        assert!(!FileAction::Redo.enabled(&h.app));
    }

    #[test]
    fn application_bar_tooltips_name_the_next_model_undo_and_redo() {
        fn contains_text(shape: &egui::Shape, expected: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text() == expected,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, expected)),
                _ => false,
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let depth = h.app.session.undo.len();
        for language in ["en", "de"] {
            h.call("ui.prefs", json!({"language":language}));
            for (handle, command, caption) in [("undo", "edit.undo", "ui.undo"), ("redo", "edit.redo", "ui.redo")] {
                h.step(&json!({"move":{"handle":format!("appbar:{handle}")}})).unwrap();
                h.frames(100);
                let keys = crate::keymap::keys(&h.app, command).iter().map(|key| crate::ui_kit::chord_label(key)).collect::<Vec<_>>().join(", ");
                let action = h.app.tr_label("Box");
                if language == "de" {
                    assert_ne!(action, "Box", "the saved source label is translated");
                }
                let expected = format!("{} ({keys})\n{action}", h.app.tr_by_id(caption));
                assert!(h.shapes.iter().any(|shape| contains_text(&shape.shape, &expected)), "the painted {handle} tooltip shows {expected:?}");
                h.step(&json!({"click":{"handle":format!("appbar:{handle}")}})).unwrap();
                assert_eq!(h.app.session.undo.len(), if handle == "undo" { depth - 1 } else { depth });
            }
        }
    }

    #[test]
    fn model_history_tooltips_filter_ownership_and_keep_other_contexts_generic() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let base = "Undo (custom key)".to_string();
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), base);
        app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let model_tip = model_history_tip(&app, &app.session.undo, base.clone(), true);
        assert_eq!(model_tip, format!("{base}\n{}", app.tr_label("Box")));
        let mut drawing = solidcraft_engine::Snapshot::of(&app.session, "Drawing-only step");
        drawing.part = Some(42);
        app.session.undo.push(drawing);
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), model_tip, "skip another owner's later step");
        app.session.open_drawing = Some(42);
        app.session.model_focus = false;
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), base);
        app.session.model_focus = true;
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), model_tip);
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), false), base, "keep Home/loading text");
        app.session.undo.push(solidcraft_engine::Snapshot::of(&app.session, "Synthetic grouped action"));
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), format!("{base}\nSynthetic grouped action"));
        app.session.undo.last_mut().unwrap().label.clear();
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), base, "do not guess an unnamed action");
        app.session.undo.last_mut().unwrap().label = "Synthetic grouped action".into();
        app.session.open_drawing = None;
        assert_ne!(model_history_tip(&app, &app.session.undo, base.clone(), true), base);
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        assert!(app.session.forms_prototype.is_some());
        assert_eq!(model_history_tip(&app, &app.session.undo, base.clone(), true), base, "Forms uses its own history");
    }

    #[test]
    fn undo_and_redo_actions_follow_the_form_being_edited() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let offered = |app: &SolveApp| (FileAction::Undo.enabled(app), FileAction::Redo.enabled(app));
        let gesture = |app: &SolveApp| crate::mouse_gesture::item(app, "undo").unwrap().enabled;
        let faces = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().inspect()["faces"].as_array().unwrap().len();

        // A new design has no steps of its own, the Form has.
        h.app.session.execute("form.prototype.create", &json!({"segments":[1,1,1],"size":10})).unwrap();
        assert_eq!(offered(&h.app), (false, false));
        h.app.session.execute("form.prototype.topology", &json!({"tool":"subdivide","faces":[0]})).unwrap();
        let split = faces(&h.app);
        assert_eq!(offered(&h.app), (true, false));
        assert!(gesture(&h.app));
        FileAction::Undo.run(&mut h.app);
        assert_eq!(faces(&h.app), 6);
        assert_eq!(offered(&h.app), (false, true));
        FileAction::Redo.run(&mut h.app);
        assert_eq!(faces(&h.app), split);

        // The design's steps are not offered in place of the Form's.
        h.app.session.execute("form.prototype.close", &json!({})).unwrap();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.execute("form.prototype.create", &json!({"segments":[1,1,1],"size":10})).unwrap();
        assert_eq!(offered(&h.app), (false, false));
        assert!(!gesture(&h.app));
    }

    #[test]
    fn native_menu_actions_share_settings_and_unsaved_quit() {
        let mut h = crate::scenario::Harness::new();
        FileAction::Settings.run(&mut h.app);
        assert!(h.app.prefs_window.shell.open);
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        FileAction::Quit.run(&mut h.app);
        assert!(!h.app.quit_requested);
        assert!(h.app.docs.quitting.is_some());
    }

    #[test]
    fn native_menu_actions_disable_save_on_home() {
        let mut h = crate::scenario::Harness::new();
        // New Drawing is there with drawings on (Preferences > Design > Drawings).
        h.app.home.open = true;
        assert!(!FileAction::Save.enabled(&h.app));
        assert!(!FileAction::SaveAs.enabled(&h.app));
        assert!(!FileAction::SaveAll.enabled(&h.app));
        assert!(FileAction::New.enabled(&h.app));
        assert!(FileAction::Open.enabled(&h.app));
        assert!(FileAction::Settings.enabled(&h.app));
        assert!(!FileAction::Export("step").enabled(&h.app));
        assert!(!FileAction::ExportMesh("stl").enabled(&h.app));
        assert!(!FileAction::Command("document.metadata").enabled(&h.app));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        assert!(!FileAction::NewDrawing.enabled(&h.app), "Home hides the design a drawing would draw");
        h.app.home.open = false;
        assert!(FileAction::Save.enabled(&h.app));
        assert!(FileAction::Export("step").enabled(&h.app));
        assert!(FileAction::NewDrawing.enabled(&h.app));
    }

    /// File › Export STEP…, STL…, 3MF…, OBJ… and URDF… each run a command of their own, so each
    /// can be given a key in Keyboard Shortcuts: the key asks where to save the file as the menu
    /// item does (STL and 3MF open Save As Mesh).
    #[test]
    fn each_export_format_has_a_key_that_starts_it() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<String>)>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push((name.to_string(), extensions.iter().map(|e| e.to_string()).collect()));
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        for (id, key) in [("file.export_step", "Alt+Shift+F7"), ("file.export_stl", "Alt+Shift+F8")] {
            crate::keymap::bind(&mut h.app, id, key, false).unwrap();
            assert_eq!(crate::keymap::effective(&h.app, id).as_deref(), Some(key), "the File menu shows it");
        }
        crate::keymap::press(&mut h.app, "Alt+Shift+F7", false);
        h.frames(3);
        h.settle();
        assert_eq!(offered.borrow().last().cloned(), Some(("Bracket.step".to_string(), vec!["step".to_string()])));
        let step = std::fs::read(h.dir.join("Bracket.step")).unwrap();
        assert!(step.starts_with(b"ISO-10303-21;"), "a STEP file is written");

        crate::keymap::press(&mut h.app, "Alt+Shift+F8", false);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("file.save_mesh"), "STL opens Save As Mesh");
        crate::dialogs::cancel(&mut h.app);
    }

    #[test]
    fn step_export_offers_saved_face_names_only_when_available() {
        fn options_enabled(rows: &[crate::ui_kit::Item]) -> Option<bool> {
            rows.iter().find_map(|row| if row.id == "export_step_options" { Some(row.enabled) } else { options_enabled(&row.children) })
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":14,"width":14,"height":8,"body_name":"Air"})).unwrap();
        h.app.session.doc_mut().name = "Airbox".into();
        h.app.run("named_selection.save", json!({"name":"parts","items":[{"type":"body","name":"Air"}]})).unwrap();
        // STEP options is always offered, for its GD&T; the face names only with a group of faces.
        assert_eq!(options_enabled(&file_rows(&h.app)), Some(true));
        run_file_row(&mut h.app, "export_step_options");
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:step:named_selections").is_none());
        assert!(crate::scenario::handle_at("dialog:step:pmi").is_some());
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        let faces: Vec<_> = (0..6).map(|index| json!({"type":"face","body":"Air","index":index})).collect();
        h.app.run("named_selection.save", json!({"name":"outer","items":faces})).unwrap();
        h.app.disk_prompt = true;
        assert_eq!(options_enabled(&file_rows(&h.app)), Some(false));
        run_file_row(&mut h.app, "export_step_options");
        assert!(h.app.dialog.is_none());
        h.app.disk_prompt = false;
        assert_eq!(options_enabled(&file_rows(&h.app)), Some(true));
        let path = h.dir.join("Airbox.step");
        run_file_row(&mut h.app, "file.export_step");
        h.frames(3);
        h.settle();
        assert!(h.app.dialog.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap().matches("ADVANCED_FACE('',").count(), 6);

        for (width, height, lang, checked) in [(1280, 720, "en", true), (640, 480, "de", false)] {
            h.app.preferences.language = lang.into();
            h.call("ui.resize", json!({"width":width,"height":height}));
            run_file_row(&mut h.app, "export_step_options");
            h.frames(3);
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::StepExport { named_selections: false, .. })));
            assert!(crate::scenario::handle_at("dialog:step:named_selections").is_some());
            if checked {
                h.step(&json!({"click":{"handle":"dialog:step:named_selections"}})).unwrap();
                // A save prompt can also appear after opening options. The export can be retried.
                h.app.disk_prompt = true;
                let dialog = h.app.dialog.take().unwrap();
                assert!(crate::dialogs::run_dialog(&mut h.app, &dialog).is_err());
                h.app.dialog = Some(dialog);
                h.app.disk_prompt = false;
            }
            h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
            h.frames(3);
            h.settle();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.matches("ADVANCED_FACE('outer',").count(), if checked { 6 } else { 0 });
            assert_eq!(text.matches("ADVANCED_FACE('',").count(), if checked { 0 } else { 6 });
        }
    }

    /// STEP options › Include GD&T and dimensions: greyed out while the model has none; ticked, the
    /// file holds them, the status line says how many, and what is left out is in Messages. The
    /// file opened with the same tick brings the datums and tolerances back, and that design, which
    /// has a component, exports them again.
    #[test]
    fn step_options_write_gdt_and_the_import_options_read_it_back() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let target = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let chosen = target.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.borrow().clone())))));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
        // Opens the options, ticks the box when it can be, exports to `file`, and gives its text.
        let export = |h: &mut crate::scenario::Harness, file: &str| {
            let path = h.dir.join(file);
            *target.borrow_mut() = path.to_string_lossy().into_owned();
            run_file_row(&mut h.app, "export_step_options");
            h.frames(3);
            h.step(&json!({"click":{"handle":"dialog:step:pmi"}})).unwrap();
            h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
            h.frames(3);
            h.settle();
            std::fs::read_to_string(path).unwrap()
        };
        let status = |h: &crate::scenario::Harness| h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(!export(&mut h, "none.step").contains("DATUM"), "greyed out: a click leaves it off");
        assert!(!status(&h).contains("GD&T"), "{}", status(&h));

        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [20, 15, 0]}, "at": [0, -10]})).unwrap();
        h.app
            .run(
                "annotation.frame.add",
                json!({"plane": plane, "controls": {"face": [20, 15, 10]}, "at": [0, 30], "characteristic": "parallelism", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
            )
            .unwrap();
        h.app
            .run(
                "sketch.dimension",
                json!({"sketch": plane, "entities": [{"edge": [0, 0, 5], "body": "Block"}, {"edge": [40, 0, 5], "body": "Block"}], "text_at": [20, -15]}),
            )
            .unwrap();
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Deburr"})).unwrap();
        let text = export(&mut h, "gdt.step");
        assert_eq!((text.matches("DATUM_FEATURE(").count(), text.matches("PARALLELISM_TOLERANCE(").count()), (1, 1), "{text}");
        let line = status(&h);
        assert!(line.contains("GD&T written: datums 1, tolerances 1, dimensions 1.") && line.contains("Left out: 1"), "{line}");
        let said = |h: &crate::scenario::Harness, text: &str| h.app.messages.iter().any(|m| m.text.contains(text));
        assert!(said(&h, "GD&T not written: 1 note"), "the note is listed with why");

        // The plain STEP… row writes none, and says so. A format that never holds it says nothing.
        let path = h.dir.join("plain.step");
        *target.borrow_mut() = path.to_string_lossy().into_owned();
        run_file_row(&mut h.app, "file.export_step");
        h.frames(3);
        h.settle();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("DATUM_FEATURE("));
        let left_out = "GD&T and dimensions left out: STEP options… can include them.";
        assert!(status(&h).ends_with(left_out), "{}", status(&h));
        exported(&mut h.app, "plain.stl", &json!({}), false);
        assert!(!status(&h).contains("GD&T"), "{}", status(&h));

        // Open it with the tick on.
        let file = h.dir.join("gdt.step").to_string_lossy().into_owned();
        crate::file_load::begin(&mut h.app, &file, false);
        h.frames(3);
        h.step(&json!({"click":{"handle":"import_options:pmi"}})).unwrap();
        h.step(&json!({"click":{"handle":"import_options:ok"}})).unwrap();
        h.settle();
        assert!(h.app.session.doc.annotations.has_pmi() && !h.app.session.doc.occurrences.is_empty());
        let line = status(&h);
        assert!(line.contains("GD&T read in: datums 1, tolerances 1.") && line.contains("Left out: 1"), "{line}");
        assert!(said(&h, "GD&T not read in:"), "the dimension is listed with why");
        let text = export(&mut h, "again.step");
        assert_eq!((text.matches("DATUM_FEATURE(").count(), text.matches("PARALLELISM_TOLERANCE(").count()), (1, 1), "a flat file: {text}");
    }

    /// #36562: STEP options › AP242 edition: as it starts the file is the one the plain STEP… row
    /// writes. Choosing Edition 2, 3 or 4 sets the declaration with or without the other options.
    #[test]
    fn step_options_choose_the_edition_the_file_declares() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let target = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let chosen = target.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.borrow().clone())))));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
        let export = |h: &mut crate::scenario::Harness, row: &str, edition: Option<&str>| {
            let path = h.dir.join("block.step");
            *target.borrow_mut() = path.to_string_lossy().into_owned();
            run_file_row(&mut h.app, row);
            h.frames(3);
            if let Some(edition) = edition {
                h.step(&json!({"click":{"handle":"dialog:step:edition"}})).unwrap();
                h.frames(2);
                h.step(&json!({"click":{"handle":format!("dialog:AP242 edition:{edition}")}})).unwrap();
                h.frames(2);
            }
            if row == "export_step_options" {
                h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
                h.frames(3);
            }
            h.settle();
            std::fs::read_to_string(path).unwrap()
        };
        let plain = export(&mut h, "file.export_step", None);
        assert!(plain.contains("{ 1 0 10303 442 1 1 4 }"));
        assert_eq!(export(&mut h, "export_step_options", None), plain);
        for (edition, declared) in [
            ("step_export.edition_2", "{ 1 0 10303 442 3 1 4 }"),
            ("step_export.edition_3", "{ 1 0 10303 442 4 1 4 }"),
            ("step_export.edition_4", "{ 1 0 10303 442 7 1 4 }"),
        ] {
            let text = export(&mut h, "export_step_options", Some(edition));
            assert!(text.contains(declared) && text.contains("MANIFOLD_SOLID_BREP("), "{edition}: {text}");
        }
    }

    /// #34015: STEP options › Length unit: as it starts the file is the one the plain STEP… row
    /// writes; another unit is what the file is then written in, with the box the same size.
    #[test]
    fn step_options_choose_the_length_unit_of_the_file() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("block.step");
        let chosen = path.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
        run_file_row(&mut h.app, "file.export_step");
        h.settle();
        let plain = std::fs::read_to_string(&path).unwrap();
        for unit in [None, Some("cm"), Some("m"), Some("in"), Some("ft")] {
            run_file_row(&mut h.app, "export_step_options");
            h.frames(3);
            if let Some(unit) = unit {
                h.step(&json!({"click":{"handle":"dialog:step:unit"}})).unwrap();
                h.frames(2);
                h.step(&json!({"click":{"handle":format!("dialog:Length unit:step_export.unit_{unit}")}})).unwrap();
                h.frames(2);
            }
            h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
            h.frames(3);
            h.settle();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text == plain, unit.is_none(), "{unit:?}");
            assert_eq!(text.contains("CONVERSION_BASED_UNIT('INCH'"), unit == Some("in"));
            assert_eq!(text.contains("CONVERSION_BASED_UNIT('FOOT'"), unit == Some("ft"));
            let read = solidcraft_kernel::step_import(&text).unwrap();
            let volume = solidcraft_kernel::measure(&read.bodies[0].body).unwrap().volume;
            assert!((volume - 12_000.0).abs() < 1e-3, "{unit:?}: {volume}");
        }
    }

    /// #40200: STEP options and IGES options › Sketch curves starts off, and the file is then the one
    /// the plain row writes. Ticked, a design with nothing but a sketch exports its curves, with
    /// the writer that has them also when exports go through cadmpeg.
    #[test]
    fn export_options_write_the_curves_of_sketches() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let target = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let chosen = target.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.borrow().clone())))));
        h.app.run("sketch.create3d", json!({"name":"Rim line"})).unwrap();
        h.app.run("sketch.line3d", json!({"points":[[1,2,3],[11,22,23]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let export = |h: &mut crate::scenario::Harness, row: &str, file: &str, tick: bool| {
            let path = h.dir.join(file);
            let _ = std::fs::remove_file(&path);
            *target.borrow_mut() = path.to_string_lossy().into_owned();
            run_file_row(&mut h.app, row);
            h.frames(3);
            // In a small window the tick is further down the card, which scrolls.
            for _ in 0..if tick { 12 } else { 0 } {
                if h.step(&json!({"click":{"handle":"dialog:export:sketch_curves"}})).is_ok() {
                    break;
                }
                let card = crate::scenario::rect_of("dialog:card").unwrap().center();
                h.call("ui.scroll", json!({"x":card.x,"y":card.y,"delta":-30}));
                h.frames(3);
            }
            if row.ends_with("_options") {
                h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
                h.frames(3);
            }
            h.settle();
            std::fs::read_to_string(path).ok()
        };
        let status = |h: &crate::scenario::Harness| h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let rows = [
            ("file.export_step", "export_step_options", "rim.step", "GEOMETRIC_CURVE_SET('Rim line'"),
            ("export_iges", "export_iges_options", "rim.igs", "8HRim line"),
        ];
        for (_, options, file, _) in rows {
            assert_eq!(export(&mut h, options, file, false), None);
            assert!(status(&h).contains("no bodies"), "{}", status(&h));
        }
        // The IGES window says which format it is for, not only the name of the command.
        run_file_row(&mut h.app, "export_iges_options");
        h.frames(3);
        assert!(h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == "Export IGES")));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        for (width, height, lang, cadmpeg) in [(1280, 720, "en", false), (640, 480, "de", true)] {
            h.app.preferences.language = lang.into();
            h.app.preferences.cadmpeg_export = cadmpeg;
            h.call("ui.resize", json!({"width":width,"height":height}));
            for (_, options, file, set) in rows {
                let text = export(&mut h, options, file, true).unwrap_or_else(|| panic!("{file}: {}", status(&h)));
                assert!(text.contains(set), "{text}");
            }
        }
        h.app.preferences.cadmpeg_export = false;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
        for (plain, options, file, set) in rows {
            let before = export(&mut h, plain, file, false).unwrap();
            assert!(!before.contains(set));
            // But for the time in the header, which may be a second later.
            let same = |text: &str| {
                text.lines().filter(|l| !l.starts_with("FILE_NAME(") && l.as_bytes().get(72) != Some(&b'G')).collect::<Vec<_>>().join("\n")
            };
            assert_eq!(same(&export(&mut h, options, file, false).unwrap()), same(&before));
            assert!(export(&mut h, options, file, true).unwrap().contains(set));
        }
    }

    /// The GD&T counts join the status about the file: its text, its error and its Undo stay. A
    /// status about something else is replaced.
    #[test]
    fn the_gdt_counts_keep_what_the_status_line_says_and_offers() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let reply = json!({"pmi": {"datums": 2, "tolerances": 3}});
        app.set_status("1 body could not be read", true);
        app.status_undo = true;
        say_pmi_read(&mut app, &reply, true);
        let counts = "GD&T read in: datums 2, tolerances 3.";
        assert_eq!(app.status.as_ref().map(|s| (s.0.clone(), s.2)), Some((format!("1 body could not be read · {counts}"), true)));
        assert!(app.status_undo);
        say_pmi_read(&mut app, &reply, false);
        assert_eq!(app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((counts, false)));
        say_pmi_read(&mut app, &json!({}), false);
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some(counts), "a file read without its GD&T says nothing of it");
    }

    /// File › Export MJCF… offers the usual `.xml` name and writes MuJoCo's format there, which a
    /// `.xml` path alone would not pick (#20786).
    #[test]
    fn file_menu_exports_mjcf_as_an_xml_file() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<String>)>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push((name.to_string(), extensions.iter().map(|e| e.to_string()).collect()));
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        run_file_row(&mut h.app, "file.export_mjcf");
        h.frames(3);
        h.settle();
        assert_eq!(offered.borrow().last().cloned(), Some(("Bracket.xml".to_string(), vec!["xml".to_string()])));
        let xml = std::fs::read_to_string(h.dir.join("Bracket.xml")).unwrap();
        assert!(xml.contains("<mujoco"), "an MJCF model is written: {xml}");
    }

    /// The plane is the XY (Top) plane: origin at zero, sketch x = +X, sketch y = +Y. Read field by
    /// field, so the app's tests name no kernel type (kernel-layer.md §3).
    #[cfg(not(target_arch = "wasm32"))]
    macro_rules! on_top_plane {
        ($plane:expr) => {{
            let p = $plane;
            (p.origin.x, p.origin.y, p.origin.z, p.x.x, p.x.y, p.x.z, p.y.x, p.y.y, p.y.z) == (0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0)
        }};
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn file_menu_opens_svg_with_placement_in_a_new_unsaved_design() {
        use crate::dialogs::Kind;
        use crate::dialogs_insert_drawing::Align;
        use crate::scenario::{Harness, handle_at};

        let mut h = Harness::new();
        let name = "plate.SvG";
        let path = h.dir.join(name);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 72"><rect width="144" height="72"/></svg>"#;
        std::fs::write(&path, svg).unwrap();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "YZ"})).unwrap();
        h.settle();
        let original = h.app.session.doc.to_json();
        let original_id = h.app.session.document_id.clone();
        let sketch = h.app.session.active_sketch;
        let pick = |h: &mut Harness, shortcut: bool| {
            h.step(&json!({"choose_file": name})).unwrap();
            if shortcut {
                h.step(&json!({"key": "O", "cmd": true})).unwrap();
            } else {
                h.step(&json!({"click": {"handle": "appbar:file"}})).unwrap();
                h.step(&json!({"widget": "Open…"})).unwrap();
            }
            h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 4}}})).unwrap();
        };

        pick(&mut h, false);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the SVG placement dialog is open") };
        assert_eq!(p.align, Align::Origin, "the default Open placement keeps file coordinates");
        for control in ["dialog:insert:dpi", "dialog:insert:simplify", "dialog:insert:scale"] {
            assert!(handle_at(control).is_some(), "the dialog shows {control}");
        }
        assert!(handle_at("dialog:insert:group").is_none(), "Open keeps the placement controls that create a new design");
        assert!(on_top_plane!(h.app.preview.sketches[0].sketch.plane), "the preview sketch is on the XY plane");
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.docs.count(), 1);
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.session.active_sketch, sketch);
        assert_eq!(h.app.docs.count(), 1);

        pick(&mut h, false);
        std::fs::remove_file(&path).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "the failed open is reported");
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.docs.count(), 1);

        std::fs::write(&path, svg).unwrap();
        pick(&mut h, true);
        let Kind::InsertDrawing(p) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("the SVG placement dialog is open") };
        assert!(p.opens_design());
        (p.align, p.x, p.y, p.scale, p.angle, p.dpi) = (Align::Middle, 12.0, -8.0, 2.0, 90.0, 72.0);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();

        assert_eq!(h.app.docs.count(), 2);
        assert_ne!(h.app.session.document_id, original_id);
        assert_eq!(h.app.session.doc.name, "plate");
        assert!(h.app.session.path.is_none() && h.app.session.is_dirty());
        let state = h.app.session.world_state().unwrap();
        let imported = &state.sketches[0];
        assert!(on_top_plane!(imported.plane), "the imported sketch is on the XY plane");
        assert_eq!(imported.sketch.curves.len(), 4);
        let near = |actual: f64, expected: f64| (actual - expected).abs() < 1e-6;
        let limits = imported.sketch.points.iter().fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN], |[lx, hx, ly, hy], p| {
            [lx.min(p.pos.x), hx.max(p.pos.x), ly.min(p.pos.y), hy.max(p.pos.y)]
        });
        assert!(limits.into_iter().zip([-13.4, 37.4, -58.8, 42.8]).all(|(a, b)| near(a, b)), "{limits:?}");
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, original_id);
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.session.active_sketch, sketch);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn svg_open_respects_ask_import_options_preference() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(h.app.preferences.ask_import_options);
        h.call("ui.prefs", json!({"open": "General"}));
        crate::prefs::reveal_preference(&mut h, "prefs:ask_import_options");
        h.step(&json!({"click": {"handle": "prefs:ask_import_options"}})).unwrap();
        let reply = h.call("ui.prefs", json!({"button": "ok"}));
        assert_eq!(reply["result"]["ask_import_options"], false, "{reply}");
        let mut restored = SolveApp::new(Default::default(), Default::default());
        restored.load_prefs(&h.app.prefs());
        assert!(!restored.preferences.ask_import_options);

        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect width="20" height="10"/></svg>"#;
        for (name, shortcut) in [("menu", false), ("shortcut", true)] {
            let file = format!("{name}.svg");
            std::fs::write(h.dir.join(&file), svg).unwrap();
            h.step(&json!({"choose_file": file})).unwrap();
            if shortcut {
                h.step(&json!({"key": "O", "cmd": true})).unwrap();
            } else {
                h.step(&json!({"click": {"handle": "appbar:file"}})).unwrap();
                h.step(&json!({"widget": "Open…"})).unwrap();
            }
            h.settle();
            assert!(h.app.dialog.is_none(), "{name} opens directly");
            assert_eq!(h.app.session.doc.name, name);
            assert!(h.app.session.path.is_none() && h.app.session.is_dirty());
            assert_eq!(h.app.session.world_state().unwrap().sketches[0].sketch.curves.len(), 4);
        }

        h.step(&json!({"choose_file": "menu.svg"})).unwrap();
        h.app.start("sketch.insert_svg");
        h.step(&json!({"until": {"dialog": "InsertDrawing"}})).unwrap();
        let Some(crate::dialogs::Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("Insert SVG opens the placement dialog")
        };
        assert!(!p.opens_design());
    }

    /// File › Export › IGES… offers an `.igs` name and writes an IGES file there; Export STEP
    /// writes STEP whatever the name (#29685).
    #[test]
    fn file_menu_exports_an_iges_file() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<String>)>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push((name.to_string(), extensions.iter().map(|e| e.to_string()).collect()));
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        run_file_row(&mut h.app, "export_iges");
        h.frames(3);
        h.settle();
        assert_eq!(offered.borrow().last().cloned(), Some(("Bracket.igs".to_string(), vec!["igs".to_string()])));
        let text = std::fs::read_to_string(h.dir.join("Bracket.igs")).unwrap();
        // IGES's fixed 80-column lines: column 73 of the first line is the Start section's `S`.
        assert_eq!(text.lines().next().and_then(|line| line.chars().nth(72)), Some('S'), "an IGES file is written: {text}");
    }

    /// File › Export › Visible bodies only (#26619): off by default, a tick that keeps the menu open
    /// and stays as last ticked. Ticked, STEP from the File menu leaves the hidden body out and the
    /// status line says so; design JSON, which writes the whole design, still exports; Export STL
    /// opens Save As Mesh with the visible body in Bodies. Unticked, STEP writes every body.
    #[test]
    fn file_menu_exports_only_the_visible_bodies_while_ticked() {
        use crate::selection::SelectionExt as _;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let target = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let chosen = target.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.borrow().clone())))));
        for (name, x) in [("Shown", 0), ("Hidden", 10)] {
            h.app
                .run("solid.box", json!({"body_name": name, "length": 2, "width": 3, "height": 4, "corner": [x, 0, 0], "operation": "new"}))
                .unwrap();
        }
        h.app.run("browser.visibility", json!({"visible": false, "items": ["Hidden"]})).unwrap();
        let tick = |app: &SolveApp| {
            let rows = file_rows(app);
            let export = rows.iter().find(|row| row.id == "file.menu.export").expect("File has Export");
            export.children.iter().find(|row| row.id == EXPORT_VISIBLE_ONLY).cloned().expect("Export has the tick")
        };
        // Exports from the File menu to `file`, and the solids the STEP file holds.
        let export = |h: &mut crate::scenario::Harness, row: &str, file: &str| {
            let path = h.dir.join(file);
            *target.borrow_mut() = path.to_string_lossy().into_owned();
            run_file_row(&mut h.app, row);
            h.frames(3);
            h.settle();
            std::fs::read_to_string(path).unwrap().matches("MANIFOLD_SOLID_BREP(").count()
        };
        assert!(!h.app.preferences.export_visible_only, "off by default");
        let row = tick(&h.app);
        assert_eq!(row.checked, Some(false));
        assert!(row.keep_open && row.enabled, "a tick that leaves the menu open");
        assert_eq!(export(&mut h, "file.export_step", "all.step"), 2, "unticked: every body, as before");
        let line = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(!line.contains("visible bodies only"), "{line}");

        run_file_row(&mut h.app, EXPORT_VISIBLE_ONLY);
        assert!(h.app.preferences.export_visible_only && tick(&h.app).checked == Some(true), "ticked, and kept");
        assert_eq!(export(&mut h, "file.export_step", "visible.step"), 1, "ticked: the hidden body is left out");
        let line = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(line.ends_with("(visible bodies only)"), "the status line says the tick was on: {line}");
        // Design JSON refuses `visible_only`: the tick leaves it out, and the export still runs.
        *target.borrow_mut() = h.dir.join("design.json").to_string_lossy().into_owned();
        run_file_row(&mut h.app, "export_json");
        h.frames(3);
        h.settle();
        assert!(h.dir.join("design.json").is_file(), "design JSON is written whole");
        run_file_row(&mut h.app, "file.export_stl");
        let dialog = h.app.dialog.as_ref().expect("Export STL opens Save As Mesh");
        assert_eq!(crate::selection::items(&dialog.inputs, 0).body_names(), ["Shown"], "Bodies starts with the visible body");
        crate::dialogs::cancel(&mut h.app);

        run_file_row(&mut h.app, EXPORT_VISIBLE_ONLY);
        assert!(!h.app.preferences.export_visible_only);
        assert_eq!(export(&mut h, "file.export_step", "again.step"), 2, "unticked again: every body");
    }

    /// A format that writes bodies is refused on a design with none before anything is asked, in
    /// the words `file.export` refuses it with.
    #[test]
    fn an_export_with_no_bodies_to_write_is_refused_before_anything_is_asked() {
        let mut h = crate::scenario::Harness::new();
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = asked.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| {
            seen.set(seen.get() + 1);
            Box::pin(std::future::ready(None))
        }));
        for ext in ["step", "igs", "obj", "glb", "usd", "3dm"] {
            h.app.status = None;
            crate::toolbar::export(&mut h.app, ext);
            h.frames(2);
            assert_eq!(asked.get(), 0, "{ext}: no file asked for");
            assert!(h.app.dialog.is_none(), "{ext}: no options asked for");
            let said = h.app.status.clone().map(|(text, _, error)| (text, error));
            assert_eq!(said, Some(("nothing to export: the design has no bodies".to_string(), true)), "{ext}");
            let refused = h.app.session.execute("file.export", &json!({"path": h.dir.join(format!("empty.{ext}"))})).unwrap_err().to_string();
            assert!(refused.contains("nothing to export: the design has no bodies"), "{ext}: {refused}");
        }
        // SDF writes a model of a design without bodies, so its options are asked for as before.
        crate::toolbar::export(&mut h.app, "sdf");
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::SdfExport(_))));
        let model = crate::dialogs_sdf::params(&crate::dialogs_sdf::SdfExport::default(), &h.dir.join("empty").to_string_lossy());
        h.app.session.execute("file.export", &model).unwrap();
        assert!(h.dir.join("empty").join("model.sdf").is_file());
        h.app.dialog = None;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        crate::toolbar::export(&mut h.app, "step");
        assert_eq!(asked.get(), 1, "with a body the file is asked for, as before");
    }

    /// File › Export SDF Model… first asks whether gravity pulls on the links (on unless unticked),
    /// how `model.sdf` names its meshes (relative to it unless chosen otherwise) and whether the
    /// bodies collide as simple shapes (off unless ticked), then offers the model's name with no
    /// `.sdf` ending and no file type: the name given is the model's folder, with `model.sdf` and
    /// `model.config` in it and the meshes in its `meshes/` folder.
    #[test]
    fn file_menu_exports_sdf_as_a_model_folder_of_the_name_given() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<String>)>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push((name.to_string(), extensions.iter().map(|e| e.to_string()).collect()));
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        // The menu item opens the dialog, gravity on, files named relative to model.sdf and meshes
        // as collisions; its Export button asks for the folder.
        let export_with = |h: &mut crate::scenario::Harness, form: crate::dialogs_sdf::SdfExport| {
            run_file_row(&mut h.app, "file.export_sdf");
            let Some(crate::dialogs::Kind::SdfExport(shown)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no SDF dialog") };
            assert!(shown.gravity && shown.mesh_paths == 0 && !shown.simple_collisions, "{shown:?}");
            // The panel is headed by File > Export SDF Model, not by File > Export.
            assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("file.export_sdf"));
            h.app.dialog = None;
            crate::dialogs_sdf::run(&mut h.app, &form).unwrap();
            h.frames(3);
            h.settle();
        };
        let export = |h: &mut crate::scenario::Harness, gravity: bool| {
            export_with(h, crate::dialogs_sdf::SdfExport { gravity, ..crate::dialogs_sdf::SdfExport::default() });
        };
        export(&mut h, false);
        assert_eq!(offered.borrow().last().cloned(), Some(("Bracket".to_string(), Vec::new())));
        let folder = h.dir.join("Bracket");
        let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
        assert!(sdf.contains("<model name=\"Bracket\">") && sdf.contains("<uri>meshes/"), "{sdf}");
        // The assembly as a simulator moves it: its links (here the base, holding the box), not
        // one static link, each link out of gravity's pull when unticked.
        assert!(sdf.contains("<static>false</static>") && sdf.contains("<link name=\"base_link\">"), "{sdf}");
        assert_eq!(sdf.matches("<gravity>false</gravity>").count(), sdf.matches("<link ").count(), "{sdf}");
        assert!(folder.join("model.config").is_file());
        assert!(std::fs::read_dir(folder.join("meshes")).unwrap().count() == 1, "the box's STL");
        assert!(!h.dir.join("Bracket.sdf").exists() && !folder.join("textures").exists(), "no images, no textures folder");

        // Left on: gravity pulls on the links, as SDFormat has it with no `<gravity>`.
        export(&mut h, true);
        let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
        assert!(!sdf.contains("<gravity>"), "{sdf}");

        // Mesh paths "model:// and file://" and Simple collision shapes ticked: model.sdf names
        // the meshes model://Bracket/…, model_file_uris.sdf beside it file:// and the folder's
        // full path, and the box collides as a box, not as its mesh.
        let both = crate::dialogs_sdf::SdfExport { mesh_paths: 3, simple_collisions: true, ..crate::dialogs_sdf::SdfExport::default() };
        export_with(&mut h, both);
        let sdf = std::fs::read_to_string(folder.join("model.sdf")).unwrap();
        assert!(sdf.contains("<uri>model://Bracket/meshes/"), "{sdf}");
        let collision = sdf.split("<collision ").nth(1).unwrap_or_default();
        assert!(collision.contains("<box><size>") && !collision.contains("<mesh>"), "{sdf}");
        let file_uris = std::fs::read_to_string(folder.join("model_file_uris.sdf")).unwrap();
        assert!(file_uris.contains("<uri>file://") && file_uris.contains("/Bracket/meshes/"), "{file_uris}");
        assert!(std::fs::read_dir(folder.join("meshes")).unwrap().count() == 1, "the box's STL, and no collision mesh");

        // A refused export says why on the status line: a regular file where the folder goes.
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, b"x").unwrap();
        export(&mut h, false);
        let (line, _, error) = h.app.status.clone().expect("a status line");
        assert!(error && line.contains("is a file"), "{line}");
        assert_eq!(std::fs::read(&folder).unwrap(), b"x", "nothing written over it");
    }

    /// What an exporter leaves out is said on the status line, and each warning stays in Messages
    /// once the chip has faded; an export with nothing left out still says just where it went.
    #[test]
    fn an_export_with_warnings_says_so_and_keeps_them_in_messages() {
        let mut h = crate::scenario::Harness::new();
        let result = json!({
            "path": "part.3dm",
            "warnings": ["Pin: written as its mesh, without its name or colour", "Loose: written as its mesh"],
            "skipped": ["Hidden"]
        });
        exported(&mut h.app, "part.3dm", &result, false);
        let (line, _, error) = h.app.status.clone().expect("a status line");
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        let skipped = tr!(language, "ui.exported_skipped", items = "Hidden");
        let expected = tr!(
            language,
            "ui.exported_with_warnings",
            path = "part.3dm",
            count = "2",
            warning = "Pin: written as its mesh, without its name or colour"
        );
        assert_eq!(line, expected + skipped.as_str());
        assert!(!error, "a warning, not a failure");
        let messages: Vec<String> = h.app.messages.iter().map(|m| m.text.clone()).collect();
        assert!(messages.iter().any(|m| m.contains("Pin: written as its mesh")), "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("Loose: written as its mesh")), "{messages:?}");

        exported(&mut h.app, "part.step", &json!({"path": "part.step"}), false);
        assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Exported part.step"));
    }

    /// The export status names the file. A file named like an English engine sentence keeps its
    /// name in German, with warnings and left-out bodies after it, and the first warning is still
    /// translated.
    #[cfg(unix)]
    #[test]
    fn german_export_status_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        let path = format!("/work/{sentence}step");
        exported(&mut h.app, &path, &json!({"path": path}), false);
        let line = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(line, format!("Exported {path}"));
        exported(&mut h.app, &path, &json!({"path": path, "warnings": [sentence], "skipped": ["Hidden"]}), false);
        let line = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        let skipped = tr!(language, "ui.exported_skipped", items = "Hidden");
        let expected = tr!(language, "ui.exported_with_warnings", path = &path, count = "1", warning = &stitch);
        assert_eq!(line, expected + skipped.as_str());
    }

    /// New designs are saved as `.sc`. A design opened from a `.solidcraft` file is saved back to
    /// that file by Save (no rename behind the user's back); Save As offers `.sc` and leaves it.
    #[test]
    fn save_offers_sc_and_keeps_an_opened_solidcraft_file() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<String>)>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            seen.borrow_mut().push((name.to_string(), extensions.iter().map(|e| e.to_string()).collect()));
            let path = dir.join(name).to_string_lossy().into_owned();
            Box::pin(std::future::ready(Some(path)))
        }));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Bracket".into();
        FileAction::Save.run(&mut h.app);
        h.frames(3);
        h.settle();
        assert_eq!(
            offered.borrow().last().map(|(n, e)| (n.as_str(), e.clone())),
            Some(("Bracket.sc", ["sc", "scprt", "scasm", "json"].map(String::from).to_vec()))
        );
        assert!(h.dir.join("Bracket.sc").is_file(), "a new design is saved as .sc");

        // A design from an earlier release.
        let old = h.dir.join("Old.solidcraft");
        std::fs::rename(h.dir.join("Bracket.sc"), &old).unwrap();
        h.app.run("doc.open", json!({"path": old.to_string_lossy()})).unwrap();
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
        let asked = offered.borrow().len();
        FileAction::Save.run(&mut h.app);
        h.frames(3);
        h.settle();
        assert_eq!(offered.borrow().len(), asked, "Save writes the opened file without asking");
        assert_eq!(h.app.session.path.as_deref(), Some(old.to_string_lossy().as_ref()));
        assert!(!h.app.session.is_dirty());
        assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&old).unwrap()).unwrap().features.len(), 2);
        assert!(!h.dir.join("Old.sc").exists() && !h.dir.join("Bracket.sc").exists(), "nothing renamed");

        FileAction::SaveAs.run(&mut h.app);
        h.frames(3);
        h.settle();
        let name = offered.borrow().last().map(|(n, _)| n.clone()).unwrap();
        assert!(name.ends_with(".sc"), "Save As offers .sc: {name}");
        assert!(h.dir.join(&name).is_file() && old.is_file(), "Save As leaves the .solidcraft file as it was");

        // A part file's Save As keeps its type: the same design, saved as a part again.
        let part = h.dir.join("Part copy.scprt");
        std::fs::copy(h.dir.join(&name), &part).unwrap();
        h.app.run("doc.open", json!({"path": part.to_string_lossy()})).unwrap();
        FileAction::SaveAs.run(&mut h.app);
        h.frames(3);
        h.settle();
        let name = offered.borrow().last().map(|(n, _)| n.clone()).unwrap();
        assert!(name.ends_with(".scprt"), "Save As offers the part's own type: {name}");
        assert!(h.app.session.path.as_deref().is_some_and(|p| p.ends_with(".scprt")));
    }

    #[test]
    fn active_form_refuses_save_as_before_requesting_a_path() {
        let mut h = crate::scenario::Harness::new();
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("unfinished Forms must be refused before a path is requested")));
        h.app.run("form.prototype.create", json!({"primitive":"box"})).unwrap();
        save_as_named(&mut h.app, "Draft", solidcraft_engine::io::DESIGN_EXT);
        let (message, _, error) = h.app.status.as_ref().unwrap();
        assert!(*error);
        assert_eq!(message, tr!(h.app, "forms.prototype.finish_before_save"));
        assert!(h.app.file_picker.is_none());
        assert!(h.app.tree.capture_prompt.is_none());
    }

    /// #8329: Save As (and Save a Copy) offer the name of the file the design came from, not the
    /// name stored in the design, which a copy of the file still carries; a design renamed since
    /// it was opened is offered its new name.
    #[test]
    fn save_as_offers_the_open_files_own_name() {
        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let (seen, dir) = (offered.clone(), h.dir.clone());
        h.app.services.pick_save = Some(Box::new(move |name, _| {
            seen.borrow_mut().push(name.to_string());
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        let ask = |h: &mut crate::scenario::Harness, how: fn(&mut SolveApp)| {
            how(&mut h.app);
            h.frames(3);
            h.settle();
            offered.borrow().last().cloned().unwrap_or_default()
        };
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Sample Plate".into();
        assert_eq!(ask(&mut h, save_as), "Sample Plate.sc", "a new design is offered its own name");
        // The same design under another file name, as copies of a file are (the report's
        // "Sample Plate-bug.solidcraft"): it is still named "Sample Plate" inside.
        let copy = h.dir.join("Sample Plate-bug.solidcraft");
        std::fs::copy(h.dir.join("Sample Plate.sc"), &copy).unwrap();
        h.app.run("doc.open", json!({"path": copy.to_string_lossy()})).unwrap();
        assert_eq!(h.app.session.doc.name, "Sample Plate");
        assert_eq!(ask(&mut h, save_as), "Sample Plate-bug.sc");
        // Saved under that name, the file is the one Save As offers next time.
        assert_eq!(h.app.session.path.as_deref(), Some(h.dir.join("Sample Plate-bug.sc").to_string_lossy().as_ref()));
        assert_eq!(ask(&mut h, save_copy), "Sample Plate-bug copy.sc");
        h.app.run("doc.open", json!({"path": copy.to_string_lossy()})).unwrap();
        // Renamed since it was opened: the new name.
        h.app.run("component.rename", json!({"component": 0, "name": "Plate Mk2"})).unwrap();
        assert_eq!(ask(&mut h, save_as), "Plate Mk2.sc");
    }

    #[test]
    fn native_menu_actions_are_disabled_behind_an_open_issue_report() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.home.recent = vec!["elsewhere.solidcraft".into()];
        h.app.issue_report.draft = Some(crate::issue_report::draft_for(&h.app, None, None));
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.docs.count(), h.app.home.recent.clone());
        for action in [
            FileAction::Undo,
            FileAction::New,
            FileAction::NewDrawing,
            FileAction::Open,
            FileAction::OpenRecent("elsewhere.solidcraft".into()),
            FileAction::ClearRecent,
            FileAction::Command("file.insert_step"),
            FileAction::Save,
            FileAction::SaveAs,
            FileAction::SaveAll,
            FileAction::SaveJson,
            FileAction::ExportMesh("stl"),
            FileAction::Export("step"),
            FileAction::Export("json"),
            FileAction::Command("document.metadata"),
            FileAction::Settings,
            FileAction::Shortcuts,
            FileAction::AgentChat,
        ] {
            assert!(!action.enabled(&h.app), "{action:?} behind the report");
            action.run(&mut h.app);
        }
        assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.docs.count(), h.app.home.recent.clone()));
        assert!(
            h.app.dialog.is_none() && h.app.file_picker.is_none() && !h.app.prefs_window.shell.open && !h.app.keymap.open && !h.app.agent_chat.open
        );
        // A focused report field still gets the menu's Undo and Redo.
        assert!(FileAction::Undo.menu_enabled(&h.app, true) && !FileAction::Undo.menu_enabled(&h.app, false));
        assert!(!FileAction::Save.menu_enabled(&h.app, true));
        // Quit waits as behind any modal window: it would switch to a design with unsaved changes
        // under the report.
        assert!(!FileAction::Quit.enabled(&h.app));
        FileAction::Quit.run(&mut h.app);
        assert!(h.app.docs.quitting.is_none() && h.app.docs.closing.is_none());
        // Help's windows wait too; Report an Issue… shows the report.
        for item in ["about", "shortcuts", "messages", "crashes", "connect", "updates"] {
            assert!(!crate::help::available(&h.app, item), "{item}");
            crate::help::run(&mut h.app, &h.ctx, item);
        }
        assert!(!h.app.help.about && !h.app.keymap.open && !h.app.messages.open && h.app.help.connect.is_none());
        assert!(!h.app.updater.open);
        assert!(crate::help::available(&h.app, "report") && crate::help::available(&h.app, "docs"));
        h.app.issue_report.draft = None;
        assert!(FileAction::Undo.enabled(&h.app) && FileAction::Settings.enabled(&h.app) && FileAction::Quit.enabled(&h.app));
        assert!(crate::help::available(&h.app, "shortcuts"));
    }

    /// A host that lists its stored designs again after a reload (the web build) must not list the
    /// ones the user cleared: each is remembered as removed, as "Remove from list" does, but its
    /// bookmark is kept (a no-op outside the Mac App Store build, so not asserted here).
    #[test]
    fn clearing_the_recent_designs_removes_each_for_good_like_remove_from_list() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.recent = vec!["/opfs/a.sc".into(), "/opfs/b.sc".into()];
        FileAction::ClearRecent.run(&mut h.app);
        assert!(h.app.home.recent.is_empty());
        assert!(h.app.home.forgotten.contains("/opfs/a.sc") && h.app.home.forgotten.contains("/opfs/b.sc"), "{:?}", h.app.home.forgotten);
        h.app.home.add_recent("/opfs/a.sc");
        assert!(!h.app.home.forgotten.contains("/opfs/a.sc") && h.app.home.forgotten.contains("/opfs/b.sc"));
    }

    #[test]
    fn native_menu_actions_share_json_save_and_recent_cleanup() {
        let mut h = crate::scenario::Harness::new();
        let path = h.dir.join("native-menu.json");
        let output = path.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(output.to_string_lossy().into_owned())))));
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        FileAction::SaveJson.run(&mut h.app);
        h.frames(3);
        h.settle();
        let bytes = std::fs::read(path).unwrap();
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_ok());
        assert!(!h.app.home.recent.is_empty());
        FileAction::ClearRecent.run(&mut h.app);
        assert!(h.app.home.recent.is_empty());
        assert!(h.app.home.opened_at.is_empty());
        assert!(!FileAction::ClearRecent.enabled(&h.app));
    }

    #[test]
    fn file_menu_submenus_support_right_and_left_keys() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Insert"}})).unwrap();
        // Move off the anchor so hover cannot reopen the child while testing the keys.
        let outside = h.app.viewport.rect.unwrap().right_bottom() - vec2(30.0, 30.0);
        h.step(&json!({"move":[outside.x,outside.y]})).unwrap();
        h.frames(3);
        // Clicking opens the flyout with focus on its anchor; Right enters its first row.
        h.step(&json!({"key":"ArrowRight"})).unwrap();
        h.frames(3);
        h.step(&json!({"key":"ArrowLeft"})).unwrap();
        h.frames(3);
        assert!(h.widget("Point Cloud…").is_none(), "Left closes the child");
        assert!(h.widget("Save As…").is_some(), "Left keeps File open");
        h.step(&json!({"key":"ArrowRight"})).unwrap();
        h.frames(3);
        assert!(h.widget("Point Cloud…").is_some(), "Right opens the focused submenu");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(3);
        assert!(h.widget("Point Cloud…").is_none(), "Escape closes the cascade");
    }

    #[test]
    fn file_menu_cascades_keep_parents_open_and_close_after_a_mesh_action() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.call("ui.resize", json!({"width":1280,"height":800}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        assert!(h.widget("STL…").is_none(), "formats stay inside their categories");
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Mesh"}})).unwrap();
        assert!(h.widget("Save As…").is_some(), "clicking a child keeps File open");
        assert!(h.widget("CAD & 2D").is_some(), "Export stays open too");
        let parent = crate::scenario::rect_of("menu:Export").unwrap();
        let category = crate::scenario::rect_of("menu:Mesh").unwrap();
        let format = crate::scenario::rect_of("menu:STL…").unwrap();
        assert!(category.left() >= parent.right(), "Export opens beside File");
        assert!(format.left() >= category.right(), "formats open beside Export");
        assert!(parent.width() < 350.0 && category.width() < 350.0, "each level hugs its own contents");
        h.step(&json!({"widget":"STL…"})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|dialog| &dialog.kind), Some(crate::dialogs::Kind::SaveMesh(_))));
        h.frames(3);
        assert!(!h.ctx.data(|data| data.get_temp::<bool>(egui::Id::unique("sc_file_menu"))).unwrap_or(false));
        assert!(h.widget("CAD & 2D").is_none(), "the entire cascade closes after dispatch");
    }

    #[test]
    fn file_menu_rows_name_their_keys_as_the_platform_names_them() {
        // The File menu rows spell their keys the way every other menu does — Cmd on macOS,
        // Ctrl elsewhere — through the shared chord label, not a literal.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let want = [("new", "Ctrl+N"), ("open", "Ctrl+O"), ("save", "Ctrl+S"), ("save_as", "Ctrl+Shift+S"), ("save_all", "Ctrl+Alt+S")];
        for (id, chord) in want {
            let row = file_rows(&h.app).into_iter().find(|item| item.id == id).expect("the File menu has the row");
            assert_eq!(row.shortcut, crate::ui_kit::chord_label(chord), "the {id} row names its key for the platform");
        }
    }

    #[test]
    fn file_menu_groups_preserve_formats_accents_and_home_enablement() {
        fn collect(rows: &[crate::ui_kit::Item], result: &mut Vec<crate::ui_kit::Item>) {
            for item in rows {
                result.push(item.clone());
                collect(&item.children, result);
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let rows = file_rows(&h.app);
        let mut all = Vec::new();
        collect(&rows, &mut all);
        assert!(!all.iter().any(|item| item.id == "save_json"), "JSON remains in Save As without a duplicate row");
        for id in [
            "file.export_step",
            "export_iges",
            "file.export_view_dxf",
            "file.export_3mf",
            "file.export_stl",
            "file.export_obj",
            "export_glb",
            "export_usd",
            "file.export_urdf",
            "file.export_mjcf",
            "file.export_sdf",
            "export_json",
        ] {
            assert_eq!(all.iter().filter(|item| item.id == id).count(), 1, "each format occurs once: {id}");
            assert!(!rows.iter().any(|row| row.id == id), "{id} lives under Export");
        }
        for id in ["file.export_stl", "file.export_3mf", "file.export_obj", "file.send_to_slicer"] {
            assert_eq!(all.iter().find(|item| item.id == id).unwrap().icon, "mesh_export");
        }
        assert_eq!(all.iter().find(|item| item.id == "file.insert_mesh").unwrap().icon, "mesh_import");
        assert_eq!(solidcraft_engine_app::find_command("file.insert_mesh").unwrap().icon, "import", "other command surfaces keep their icon");
        assert_eq!(solidcraft_engine_app::find_command("file.export_obj").unwrap().icon, "export", "OBJ's mesh accent is local to File");
        for id in [
            "file.export_step",
            "export_iges",
            "file.export_view_dxf",
            "export_glb",
            "export_usd",
            "file.export_urdf",
            "file.export_mjcf",
            "file.export_sdf",
            "export_json",
        ] {
            assert_eq!(all.iter().find(|item| item.id == id).unwrap().icon, "export");
        }
        h.app.home.open = true;
        let mut on_home = Vec::new();
        collect(&file_rows(&h.app), &mut on_home);
        for item in on_home.iter().filter(|item| {
            item.id.starts_with("file.export_")
                || item.id.starts_with("file.insert_")
                || matches!(
                    item.id.as_str(),
                    "export_json" | "export_iges" | "export_scad" | "export_glb" | "export_usd" | "pointcloud.insert" | "component.insert_design"
                )
        }) {
            assert!(!item.enabled, "design action stays visible and off on Home: {}", item.id);
        }
    }

    /// A long folder must not push a recent design's file name out of its row; the hover keeps
    /// the whole path.
    #[test]
    fn open_recent_rows_lead_with_the_file_name_and_hover_the_whole_path() {
        let mut h = crate::scenario::Harness::new();
        let path = "/work/a very long folder name/and another one/Long filename of a design.sc";
        h.app.home.recent = vec![path.into(), "/opfs/plate.sc".into()];
        let rows = file_rows(&h.app);
        let recent = &rows.iter().find(|row| row.id == "file.open_recent").unwrap().children;
        assert!(recent[0].label.starts_with("Long filename of a design.sc"), "{}", recent[0].label);
        // The folder reads as Home shows it, with the home folder as `~`, wherever that is.
        let folder = crate::home::friendly_path("/work/a very long folder name/and another one");
        assert!(recent[0].label.ends_with(&format!("— {folder}")), "{}", recent[0].label);
        assert_eq!(recent[0].tip.as_deref(), Some(path));
        assert!(recent[1].label.starts_with("plate.sc") && !recent[1].label.contains('—'), "{}", recent[1].label);
    }

    #[test]
    fn file_menu_json_save_and_export_use_commands_and_keep_distinct_paths() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let dir = h.dir.clone();
        h.app.services.pick_save =
            Some(Box::new(move |name, _extensions| Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:folder"}})).unwrap();
        let json_path = h.dir.join("Menu copy.json").to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, extensions| {
            assert!(extensions.contains(&"json"), "Save As still offers JSON");
            Box::pin(std::future::ready(Some(json_path.clone())))
        }));
        h.step(&json!({"widget":"Save As…"})).unwrap();
        // Written on a worker: the window keeps drawing until it is done.
        h.settle();
        let saved = h.app.session.path.clone().unwrap();
        let bytes = std::fs::read(&saved).unwrap();
        assert!(!solidcraft_engine::io::is_design_container(&bytes));
        assert_eq!(solidcraft_engine::io::read_design(&bytes).unwrap(), *h.app.session.doc);
        h.app.session.doc_mut().name = "Exported copy".into();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, _| Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:folder"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"widget":"Design as JSON…"})).unwrap();
        assert_eq!(h.app.session.path.as_deref(), Some(saved.as_str()));
        assert!(h.dir.join("Exported copy.json").is_file());
        h.app.run("file.save", json!({})).unwrap();
        assert!(!solidcraft_engine::io::is_design_container(&std::fs::read(saved).unwrap()), "subsequent Save keeps a .json choice");
    }

    /// File › Export STL… and Export 3MF… both open the Save as mesh dialog with their format
    /// chosen (whatever was used last), and command search finds the export by format or purpose.
    #[test]
    fn file_menu_has_export_stl_and_3mf_that_open_the_mesh_dialog_with_that_format() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.preferences.save_mesh_format = "3mf".into();
        for (item, format) in [("STL…", "stl"), ("3MF…", "3mf")] {
            h.frames(3);
            h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
            h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
            h.step(&json!({"click":{"handle":"menu:Mesh"}})).unwrap();
            h.step(&json!({"widget": item})).unwrap();
            let Some(crate::dialogs::Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("{item}: no Save as mesh dialog") };
            assert_eq!(k.format_name(), format, "{item}");
            crate::dialogs::cancel(&mut h.app);
        }
        for q in ["3mf", "stl", "export 3mf", "print"] {
            let found = crate::shortcut_box::search(&h.app, q);
            assert!(found.iter().any(|r| r.0 == "file.save_mesh"), "{q}: {:?}", found.iter().map(|r| r.0).collect::<Vec<_>>());
        }
    }

    /// File › New Drawing draws the open design: it enters Drawing and shows the new drawing's first
    /// sheet, in one undo step. With nothing to draw the row is greyed and nothing changes.
    #[test]
    fn file_menu_new_drawing_opens_the_first_sheet_of_the_open_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(!FileAction::NewDrawing.enabled(&h.app), "an empty design has nothing to draw");
        FileAction::NewDrawing.run(&mut h.app);
        assert!(h.app.session.doc.drawings.is_empty() && !crate::drawing_workspace::active(&h.app));
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        let undo = h.app.session.undo.len();
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        h.step(&json!({"widget":"New Drawing"})).unwrap();
        h.frames(3);
        assert!(crate::drawing_workspace::active(&h.app), "New Drawing enters Drawing");
        assert_eq!(h.app.session.doc.drawings.len(), 1);
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        let first = h.app.run("drawing.inspect", json!({})).unwrap()["sheets"][0]["id"].clone();
        assert!(first.is_string());
        assert_eq!(crate::drawing_sheet_page::inspect(&h.app)["sheet"], first, "the first sheet is shown");
    }

    /// With the app in French, File › New Drawing makes a French drawing (#19884).
    #[test]
    fn file_menu_new_drawing_in_french_is_a_french_drawing() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "fr".into();
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        FileAction::NewDrawing.run(&mut h.app);
        assert_eq!(h.app.session.drawing("drawing.inspect").ok().map(|d| d.language.as_str()), Some("fr"));
    }

    /// A New Drawing the command refuses (the preferred template is gone) leaves the user in Design
    /// with no drawing open, so modelling goes on.
    #[test]
    fn file_menu_new_drawing_that_fails_goes_back_to_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        h.app.preferences.part_drawing_template = "no-such-template".into();
        assert!(FileAction::NewDrawing.enabled(&h.app));
        FileAction::NewDrawing.run(&mut h.app);
        assert!(!crate::drawing_workspace::active(&h.app), "back in Design");
        assert!(h.app.session.doc.drawings.is_empty() && h.app.session.open_drawing.is_none());
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5})).unwrap();
    }

    /// A New Drawing refused in Drawing leaves the user where they were: in Drawing's empty state, or
    /// on the drawing they had open.
    #[test]
    fn file_menu_new_drawing_that_fails_in_drawing_stays_in_drawing() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        let template = h.app.preferences.part_drawing_template.clone();
        crate::workspace::enter(&mut h.app, "drawing").unwrap();
        h.app.preferences.part_drawing_template = "no-such-template".into();
        FileAction::NewDrawing.run(&mut h.app);
        assert!(crate::drawing_workspace::active(&h.app), "still in Drawing's empty state");
        assert!(h.app.session.doc.drawings.is_empty());
        h.app.preferences.part_drawing_template = template;
        FileAction::NewDrawing.run(&mut h.app);
        let open = h.app.session.open_drawing;
        assert!(open.is_some());
        h.app.preferences.part_drawing_template = "no-such-template".into();
        FileAction::NewDrawing.run(&mut h.app);
        assert!(crate::drawing_workspace::active(&h.app), "still in Drawing");
        assert_eq!(h.app.session.open_drawing, open, "on the drawing that was open");
        assert_eq!(h.app.session.doc.drawings.len(), 1);
    }

    /// The browser build's File > Download design hands the open design to the host as a
    /// `.solidcraft` container named after it; a host that saves real files shows no such item.
    #[test]
    fn file_menu_download_design_hands_the_container_to_the_host() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.session.doc_mut().name = "Plate".into();
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Vec<u8>)>::new()));
        let sink = got.clone();
        h.app.services.download_design = Some(Box::new(move |name, bytes| {
            sink.borrow_mut().push((name.to_string(), bytes.to_vec()));
            Ok(())
        }));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:folder"}})).unwrap();
        h.step(&json!({"widget":"Download design"})).unwrap();
        let got = got.borrow();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "Plate.sc");
        assert!(solidcraft_engine::io::is_design_container(&got[0].1));
        assert!(h.app.session.path.is_none(), "a download is no save: the design keeps no file");
    }

    /// Ctrl+Shift+S opens Save As in the design workspace (it never saves over the current file),
    /// and the File menu shows that shortcut next to Save As (#6558).
    #[test]
    fn ctrl_shift_s_opens_save_as_in_the_workspace_and_the_file_menu_shows_the_shortcut() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        let source = h.dir.join("source.solidcraft");
        h.app.run("file.save_as", json!({"path":source})).unwrap();
        let bytes = std::fs::read(&source).unwrap();
        h.app.session.doc_mut().name = "Copy".into();
        h.frames(3);
        h.step(&json!({"key":"S","cmd":true,"shift":true})).unwrap();
        h.frames(3);
        h.settle();
        assert_eq!(h.app.session.path.as_deref(), h.dir.join("Copy.sc").to_str(), "Ctrl+Shift+S must open Save As, not save over the current file");
        assert_eq!(std::fs::read(&source).unwrap(), bytes, "Save As keeps the file the design came from");
        // The File menu shows the shortcut of the command it runs.
        let spec = solidcraft_engine_app::find_command("file.save_as").expect("file.save_as is a command");
        assert_eq!(spec.shortcut, Some("Ctrl+Shift+S"), "the File menu shows the shortcut of Save As");
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        assert!(h.widget("Save As…").is_some(), "the File menu has a Save As row");
    }

    /// Ctrl+S saves the design while a drawing is open, as it does in the model (#29427): the
    /// drawing's sheet tools did not leave it a key that is a command of its own.
    #[test]
    fn ctrl_s_saves_while_a_drawing_is_open() {
        let mut h = crate::scenario::Harness::new();
        let path = h.dir.join("drawn.solidcraft");
        h.app.run("solid.box", json!({"length":40,"width":30,"height":5})).unwrap();
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        h.app.run("drawing.create", json!({"name":"Plan"})).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let (id, sheet) = (drawing.id, drawing.sheets[0].id);
        crate::documents::view_open(&mut h.app, solidcraft_views::ViewKind::Sheet, Some(crate::sheet_views::subject(id, sheet)), false);
        h.app
            .run("drawing.note.add", json!({"anchor":{"sheet":solidcraft_engine::doc::ids::encode(sheet)},"at":[80,80],"content":"Edited"}))
            .unwrap();
        h.frames(3);
        assert!(crate::drawing_workspace::active(&h.app), "a drawing is open");
        assert!(h.app.session.is_dirty());
        h.step(&json!({"key":"S","cmd":true})).unwrap();
        h.frames(3);
        h.settle();
        assert!(!h.app.session.is_dirty(), "Ctrl+S saved the design with the drawing open");
    }

    /// A design saved as `source.sc` with the parameter `width` at 10 mm and a 10 mm plate, with
    /// the Parameters window open.
    fn saved_with_parameters() -> (crate::scenario::Harness, std::path::PathBuf) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
        h.app.run("solid.box", json!({"length":"width","width":10,"height":10})).unwrap();
        let path = h.dir.join("source.sc");
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        assert!(!h.app.session.is_dirty());
        (h, path)
    }

    fn type_over(h: &mut crate::scenario::Harness, handle: &str, text: &str) {
        h.run(&json!([{"click":{"handle":handle}}, {"key":"A","cmd":true}, {"text":text}])).unwrap();
        assert!(h.ctx.egui_wants_keyboard_input(), "the box has the keyboard");
    }

    fn save_key(h: &mut crate::scenario::Harness, save_as: bool) {
        h.step(&json!({"key":"S","cmd":true,"shift":save_as})).unwrap();
        h.frames(6);
        h.settle();
    }

    /// The expression of `width` in the design file at `path`.
    fn saved_width(path: &std::path::Path) -> String {
        let mut session = solidcraft_engine::Session::default();
        session.execute("doc.open", &json!({"path":path})).unwrap();
        session.doc.param("width").unwrap().expr.clone()
    }

    /// `width` typed as `text` in Parameters and Ctrl+S, its rebuild held off the window thread until
    /// the sender is dropped.
    fn saving_a_slow_value(text: &str) -> (crate::scenario::Harness, std::path::PathBuf, std::sync::mpsc::Sender<()>) {
        let (mut h, path) = saved_with_parameters();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        type_over(&mut h, "param:width", text);
        h.step(&json!({"key":"S","cmd":true})).unwrap();
        h.frames(6);
        assert!(h.app.deferred.is_some(), "the value computes off the window thread");
        assert_eq!(saved_width(&path), "10 mm", "nothing is written before the value is in");
        (h, path, release)
    }

    fn until_in(h: &mut crate::scenario::Harness) {
        for _ in 0..1000 {
            if h.app.deferred.is_none() && h.app.deferred_queue.is_empty() && h.app.save_typed.is_none() {
                break;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.settle();
    }

    fn status_error(h: &crate::scenario::Harness) -> String {
        h.app.status.as_ref().filter(|(_, _, error)| *error).map(|(text, ..)| text.clone()).unwrap_or_default()
    }

    /// #42084: Ctrl+S in a parameter's Expression box takes the typed value, then saves it.
    #[test]
    fn ctrl_s_in_a_parameters_box_saves_the_value_being_typed() {
        let (mut h, path) = saved_with_parameters();
        type_over(&mut h, "param:width", "15 mm");
        save_key(&mut h, false);
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "15 mm");
        assert_eq!(saved_width(&path), "15 mm", "{:?}", h.app.status);
        assert!(!h.app.session.is_dirty(), "nothing is left unsaved");
        assert!(h.app.params.is_some(), "the window stays open");
    }

    /// #42084: a value that can't be read is said so, and the file keeps waiting for a save
    /// instead of being written with the old one.
    #[test]
    fn ctrl_s_with_an_unreadable_value_says_so_and_saves_nothing() {
        // `width * 2` can be read, but not as the value of `width` itself.
        for (save_as, live, typed) in [(false, true, "12 +"), (true, true, "12 +"), (false, false, "12 +"), (false, true, "width * 2")] {
            let (mut h, path) = saved_with_parameters();
            h.app.preferences.parameters_apply_live = live;
            h.app.run("parameters.add", json!({"name":"other","expression":"1 mm"})).unwrap();
            h.app.session.doc_mut().name = "Copy".into();
            h.frames(3);
            let bytes = std::fs::read(&path).unwrap();
            // Typed a second time over the refused draft, it is refused again.
            for time in ["first", "second"] {
                h.app.status = None;
                type_over(&mut h, "param:width", typed);
                save_key(&mut h, save_as);
                assert!(status_error(&h).starts_with("The design was not saved"), "{typed}, {time}, live {live}: {:?}", h.app.status);
                let banner = h.app.params.as_ref().unwrap().banner().unwrap_or_default();
                assert!(banner.starts_with("The design was not saved"), "the window over the message says it too: {banner}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes, "{time}, live {live}: the file is as it was");
            }
            assert_eq!(h.app.session.path.as_deref(), path.to_str(), "Save As did not go on");
            assert!(h.app.session.is_dirty());
            assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm");
        }
    }

    /// #42084: a new parameter without a name is no parameter yet: the save says so instead of
    /// leaving it out, and with a name it is saved.
    #[test]
    fn ctrl_s_with_an_unnamed_new_parameter_says_so_and_saves_nothing() {
        let (mut h, path) = saved_with_parameters();
        h.app.run("parameters.add", json!({"name":"other","expression":"1 mm"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        h.frames(2);
        let bytes = std::fs::read(&path).unwrap();
        type_over(&mut h, "param:new:expression", "25 mm");
        save_key(&mut h, false);
        assert!(status_error(&h).starts_with("The design was not saved"), "{:?}", h.app.status);
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "the file is as it was");
        assert_eq!(h.app.params.as_ref().unwrap().new_expr, "25 mm", "what was typed stays in the row");
        type_over(&mut h, "param:new:name", "depth");
        save_key(&mut h, false);
        assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.param("depth").unwrap().expr, "25 mm");
    }

    /// #42084: Ctrl+Shift+S in a box is Save As with the value being typed.
    #[test]
    fn ctrl_shift_s_in_a_parameters_box_saves_the_value_in_the_new_file() {
        let (mut h, path) = saved_with_parameters();
        h.app.session.doc_mut().name = "Copy".into();
        type_over(&mut h, "param:width", "15 mm");
        save_key(&mut h, true);
        let copy = h.dir.join("Copy.sc");
        assert_eq!(h.app.session.path.as_deref(), copy.to_str(), "{:?}", h.app.status);
        assert_eq!(saved_width(&copy), "15 mm");
        assert_eq!(saved_width(&path), "10 mm", "the first file is as it was");
    }

    /// #42084: a value whose rebuild computes off the window thread is waited for, whether it is
    /// taken or refused.
    #[test]
    fn ctrl_s_waits_for_a_typed_value_that_computes_off_the_window_thread() {
        for (text, saved) in [("15 mm", "15 mm"), ("width * 2", "10 mm")] {
            let (mut h, path, release) = saving_a_slow_value(text);
            // Someone else's error meanwhile says nothing about the value.
            h.app.set_status("an unrelated failure", true);
            drop(release);
            until_in(&mut h);
            assert_eq!(saved_width(&path), saved, "{:?}", h.app.status);
            assert_eq!(status_error(&h).starts_with("The design was not saved"), saved == "10 mm", "{:?}", h.app.status);
        }
    }

    /// #42084: a second Ctrl+S from another box while the first box's value computes waits for that
    /// value too, and cancelling the computation saves nothing: the file would hold the old value.
    #[test]
    fn ctrl_s_never_saves_the_old_value_while_the_typed_one_computes() {
        let (mut h, path, release) = saving_a_slow_value("15 mm");
        h.step(&json!({"click":{"handle":"param:width"}})).unwrap();
        assert!(h.ctx.egui_wants_keyboard_input(), "another box has the keyboard");
        h.step(&json!({"key":"S","cmd":true})).unwrap();
        h.frames(6);
        assert_eq!(saved_width(&path), "10 mm", "still waiting");
        drop(release);
        until_in(&mut h);
        assert_eq!(saved_width(&path), "15 mm", "{:?}", h.app.status);

        let (mut h, path, _release) = saving_a_slow_value("15 mm");
        let bytes = std::fs::read(&path).unwrap();
        let serial = h.app.deferred.as_ref().unwrap().serial;
        crate::operations::cancel(&mut h.app, &format!("history:{serial}")).unwrap();
        until_in(&mut h);
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "a cancelled value is not saved, nor is the old one");
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm");
    }

    /// #42084: a value typed in a box left before Ctrl+S, and still computing, is waited for too.
    #[test]
    fn ctrl_s_waits_for_the_value_of_a_box_left_before() {
        for cancelled in [false, true] {
            let (mut h, path) = saved_with_parameters();
            h.app.run("parameters.add", json!({"name":"other","expression":"1 mm"})).unwrap();
            h.frames(3);
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            let (release, gate) = std::sync::mpsc::channel::<()>();
            h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
            type_over(&mut h, "param:width", "15 mm");
            h.step(&json!({"click":{"handle":"param:other"}})).unwrap();
            h.frames(2);
            assert!(h.app.deferred.is_some(), "the value computes off the window thread");
            assert!(h.ctx.egui_wants_keyboard_input(), "another box has the keyboard");
            h.step(&json!({"key":"S","cmd":true})).unwrap();
            h.frames(6);
            assert_eq!(saved_width(&path), "10 mm", "still waiting");
            let bytes = std::fs::read(&path).unwrap();
            if cancelled {
                let serial = h.app.deferred.as_ref().unwrap().serial;
                crate::operations::cancel(&mut h.app, &format!("history:{serial}")).unwrap();
                until_in(&mut h);
                assert_eq!(std::fs::read(&path).unwrap(), bytes, "neither value is saved");
            }
            drop(release);
            until_in(&mut h);
            assert_eq!(saved_width(&path), if cancelled { "10 mm" } else { "15 mm" }, "{:?}", h.app.status);
        }
    }

    /// #42084: in a sketch tool's second value box, the keyboard is back in that box after the save.
    #[test]
    fn ctrl_s_in_a_sketch_tools_second_box_hands_the_keyboard_back_to_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("sketch.sc");
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        h.settle();
        assert!(h.app.session.is_dirty());
        h.step(&json!({"start":"sketch.rectangle.two_point"})).unwrap();
        h.step(&json!({"click":{"world":[0, 0, 0]}})).unwrap();
        h.step(&json!({"move":{"world":[20, 10, 0]}})).unwrap();
        h.frames(3);
        h.run(&json!([{"text":"40"}, {"key":"Tab"}, {"text":"30"}])).unwrap();
        let height = egui::Id::unique(("sc_dim", 1usize));
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(height), "the keyboard is in Height");
        save_key(&mut h, false);
        assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(height), "and still is after the save");
        let values: Vec<_> = h.app.tool.as_ref().unwrap().dims.iter().map(|b| b.value.clone()).collect();
        assert_eq!(values, ["40", "30"], "both typed values are kept");
    }

    /// #42084: in a command's box the value stays with the open command, as in the box left by a
    /// click, and the box keeps the keyboard; the design is saved as it is.
    #[test]
    fn ctrl_s_in_extrudes_distance_box_saves_and_keeps_the_keyboard() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let path = h.dir.join("block.sc");
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.settle();
        for typed in ["12 +", "12 +,", "10 mm; 12 +"] {
            h.app.status = None;
            type_over(&mut h, "dialog:Distance", typed);
            save_key(&mut h, false);
            assert!(status_error(&h).starts_with("The design was not saved"), "{typed}: {:?}", h.app.status);
            assert!(h.app.session.is_dirty(), "{typed}");
        }
        // A pattern's spacing list and a ratio are typed in boxes of the same kind.
        for typed in ["10 mm; 20 mm;", "1:16", "12,5 mm"] {
            h.app.session.doc_mut().name.push('2');
            assert!(h.app.session.is_dirty());
            type_over(&mut h, "dialog:Distance", typed);
            save_key(&mut h, false);
            assert!(!h.app.session.is_dirty(), "{typed}: {:?}", h.app.status);
        }
        h.app.session.doc_mut().name.push('2');
        type_over(&mut h, "dialog:Distance", "12 mm");
        let field = h.ctx.memory(|memory| memory.focused());
        save_key(&mut h, false);
        assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
        assert_eq!(saved_width(&path), "10 mm");
        assert!(h.app.dialog.is_some(), "Extrude stays open");
        assert_eq!(h.ctx.memory(|memory| memory.focused()), field, "typing goes on in the box");
    }

    /// Ctrl+Alt+S saves all dirty open tabs with a writable path without switching tabs or opening
    /// Save As, and the File menu shows Save All with its shortcut.
    #[test]
    fn ctrl_alt_s_saves_all_open_tabs_without_switching_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("Ctrl+Alt+S must not open a Save As picker")));
        let first_path = h.dir.join("first.solidcraft");
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.app.run("file.save_as", json!({"path":first_path})).unwrap();
        h.app.run("solid.box", json!({"length":5,"width":6,"height":7})).unwrap();
        assert!(h.app.session.is_dirty());

        crate::documents::new_design(&mut h.app);
        let second_path = h.dir.join("second.solidcraft");
        h.app.run("solid.box", json!({"length":8,"width":9,"height":10})).unwrap();
        h.app.run("file.save_as", json!({"path":second_path})).unwrap();
        h.app.run("solid.box", json!({"length":11,"width":12,"height":13})).unwrap();
        let active_uid = h.app.session.uid;

        h.frames(3);
        h.step(&json!({"key":"S","cmd":true,"alt":true})).unwrap();
        h.frames(3);
        h.settle();

        assert_eq!(h.app.session.uid, active_uid, "Ctrl+Alt+S must preserve the active tab");
        assert!(!h.app.session.is_dirty(), "active tab must be clean after Ctrl+Alt+S");
        assert!(h.app.docs.background().all(|s| !s.is_dirty()), "saved background tab must be clean after Ctrl+Alt+S");
        let spec = solidcraft_engine_app::find_command("file.save_all").expect("file.save_all is a command");
        assert_eq!(spec.shortcut, Some("Ctrl+Alt+S"), "the File menu shows the shortcut of Save All");
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        assert!(h.widget("Save All").is_some(), "the File menu has a Save All row");
    }

    fn captured_frame(h: &mut crate::scenario::Harness) {
        let token = h.app.shots.token;
        crate::issue_report::receive(&mut h.app, token, std::sync::Arc::new(egui::ColorImage::new([2, 2], vec![Color32::GREEN; 4])));
        h.frames(3);
    }

    #[test]
    fn panel_accents_share_the_tab_mapping_but_constraints_keep_their_role() {
        for dark in [false, true] {
            for vision in solidcraft_theme::ColorVision::ALL {
                let t = Tokens::themed(dark, vision);
                for tab in TABS.iter().copied().chain(["SKETCH", "FORM", "RENDER"]) {
                    assert_eq!(panel_accent(&t, tab, "CREATE"), crate::workspace::tab_accent(&t, tab).color);
                    assert_eq!(panel_accent(&t, tab, "CONSTRAIN"), t.glyph_text);
                }
            }
        }
    }

    #[test]
    fn header_report_reserves_controls_at_normal_and_double_scale_widths() {
        use ui_kit::app_bar_layout::application::{CONTENT_PADDING, GAP, PILL_ICON};
        for physical in [900.0, 1400.0] {
            for scale in [1.0, 2.0] {
                for captions in [0.0, crate::window_chrome::WIDTH] {
                    for label in [80.0, 125.0] {
                        for layout in [HeaderLayout::DESKTOP, HeaderLayout::COMPACT] {
                            let width = physical / scale;
                            let placed = header_geometry(width, captions, label, 40.0, layout);
                            let g = placed.application.unwrap();
                            if g.report.right > g.report.left {
                                assert!(g.report.left >= 0.0 && g.report.right <= width - captions);
                                if g.visible.iter().any(|id| id == "help") {
                                    assert!((g.report.left - (g.help + app_bar::ITEM_HEIGHT / 2.0) - GAP).abs() < 0.01);
                                }
                                let expected = if g.report_labeled { CONTENT_PADDING * 2.0 + PILL_ICON + GAP + label } else { app_bar::PILL_HEIGHT };
                                assert!((g.report.right - g.report.left - expected).abs() < 0.01);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn app_bar_overflowed_search_clears_its_old_anchor_and_still_opens() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = false;
        h.app.header.search = SearchPlace::Header;
        h.call("ui.resize", json!({"width":1400,"height":720}));
        h.frames(3);
        let anchor = egui::Id::unique("sc_ribbon_search");
        assert!(h.ctx.data(|d| d.get_temp::<Rect>(anchor)).is_some());
        h.call("ui.resize", json!({"width":320,"height":720}));
        h.frames(3);
        assert!(h.ctx.data(|d| d.get_temp::<Rect>(anchor)).is_none(), "overflow clears the stale field");
        assert!(crate::scenario::rect_of("titlebar:search").is_none());
        h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"menu:appbar:overflow:search"}})).unwrap();
        assert!(h.app.ui.palette_open, "the hidden search opens from More");
    }

    /// The Update action survives the first narrow frame, without any previous registry rect.
    #[test]
    fn app_bar_overflowed_update_remains_reachable() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = false;
        h.app.updater.release = Some(crate::update::Release {
            tag: "v9999.0.0".to_string(),
            name: "Future release".to_string(),
            notes: String::new(),
            page: "https://example.invalid/release".to_string(),
            assets: Vec::new(),
            from_feed: false,
            translated_notes: None,
            notes_retry_after_s: None,
        });
        h.call("ui.resize", json!({"width":320,"height":720}));
        h.frames(3);
        assert!(crate::update::offered(&h.app).is_some());
        assert!(crate::scenario::rect_of("titlebar:update").is_none(), "Update is behind More");
        assert!(!h.app.updater.open);
        assert!(h.widget("More").is_some(), "More has its catalogue accessible name");
        assert_eq!(crate::scenario::rect_of("appbar:overflow").unwrap().size(), vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT));
        assert_eq!(crate::scenario::rect_of("appbar:overflow"), crate::scenario::rect_of("titlebar:overflow"));
        h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("menu:appbar:overflow:offered").is_some());
        h.step(&json!({"click":{"handle":"menu:appbar:overflow:offered"}})).unwrap();
        assert!(h.app.updater.open, "the overflow row opens the same Update card");
    }

    /// The 34 px bar groups brand/home, File/Save/Undo/Redo, documents, then the right cluster.
    #[test]
    fn title_bar_keeps_tabs_left_and_help_right() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.call("ui.resize", json!({"width":1400,"height":720}));
        h.frames(3);
        for gone in ["appbar:sun", "appbar:moon", "toolbar:ai"] {
            assert!(crate::scenario::handle_at(gone).is_none(), "{gone} is no longer in the title bar");
        }
        let at = |name: &str| crate::scenario::handle_at(name).unwrap_or_else(|| panic!("{name}")).x;
        let [report, _] = h.widget("Report a bug").unwrap();
        let file = h.widget("File").expect("the File menu has a label");
        assert_eq!(file[0] as f32, at("appbar:file"));
        assert_eq!(APP_BAR_HEIGHT, 34.0);
        let rect = |name: &str| crate::scenario::rect_of(name).unwrap();
        let first = rect("titlebar:separator:brand");
        let second = rect("titlebar:separator:documents");
        assert_eq!(first.size(), vec2(1.0, 16.0));
        assert_eq!(second.size(), vec2(1.0, 16.0));
        assert_eq!(first.center().y, 17.0);
        assert_eq!(second.center().y, 17.0);
        assert!(rect("titlebar:home").right() < first.left());
        assert!(first.right() < rect("appbar:file").left());
        assert!(at("appbar:file") < at("titlebar:save") && at("titlebar:save") < at("appbar:undo") && at("appbar:undo") < at("appbar:redo"));
        assert!(rect("appbar:redo").right() < second.left());
        assert!(second.right() < rect("tab:design:0").left());
        assert!(at("tab:design:0") < at("titlebar:assistant"));
        assert!(at("titlebar:assistant") < at("titlebar:preferences"));
        for name in ["titlebar:home", "titlebar:save", "appbar:undo", "appbar:redo", "titlebar:assistant", "titlebar:preferences", "appbar:help"] {
            assert_eq!(rect(name).size(), vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT));
            assert!(rect(name).top() >= 0.0 && rect(name).bottom() <= APP_BAR_HEIGHT);
        }
        if let Some(documents) = crate::scenario::rect_of("library:toggle") {
            assert_eq!(documents.size(), vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT));
        }
        assert!(at("titlebar:preferences") < at("appbar:help") && (at("appbar:help") as f64) < report);
        assert!(at("appbar:home") < at("appbar:file"));
        assert!(h.widget("Start page").is_some(), "the house button has an accessible name");
        h.step(&json!({"click":{"handle":"appbar:help"}})).unwrap();
        assert!(h.app.help.menu, "? opens the Help menu");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"appbar:home"}})).unwrap();
        assert!(h.app.home.open, "the house button shows the start page");
        let dark = h.app.ui.dark;
        h.call("ui.prefs", json!({"theme": if dark { "light" } else { "dark" }}));
        h.frames(2);
        assert_ne!(h.app.ui.dark, dark, "the theme is a preference");
    }

    #[test]
    fn header_report_button_widens_for_a_longer_translation() {
        let width_in = |language: &str| {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.custom_titlebar = true;
            h.app.preferences.language = language.into();
            h.call("ui.resize", json!({"width":1400.0,"height":720}));
            h.frames(3);
            crate::scenario::rect_of("titlebar:report").unwrap().width()
        };
        let (en, ru) = (width_in("en"), width_in("ru"));
        assert!(en > 90.0 && ru > en + 10.0, "labels determine their own width: {en}/{ru}");
    }

    #[test]
    fn the_version_link_never_covers_the_report_button() {
        for width in [700.0, 900.0, 1400.0] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.custom_titlebar = true;
            h.call("ui.resize", json!({"width":width,"height":720}));
            h.frames(3);
            // A long version (a release candidate's) gives way to the document tabs on a narrow bar.
            let Some(version) = crate::scenario::handle_at("titlebar:version") else {
                h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
                h.frames(2);
                assert!(crate::scenario::rect_of("menu:appbar:overflow:version").is_some(), "the hidden version remains reachable at {width}");
                h.step(&json!({"key":"Escape"})).unwrap();
                continue;
            };
            let report = crate::scenario::handle_at("titlebar:report").expect("the report button is drawn");
            // Its click area starts where the report button ends, so a click on that button reaches the report.
            assert!(version.x > report.x, "width {width}");
        }
    }

    /// The desktop app shows the default header layout: search in the ribbon's tab row, a
    /// labelled Report a bug, the version at the bar's right end and not in the Help menu.
    #[test]
    fn the_default_header_layout_is_the_desktop_one() {
        assert_eq!(HeaderLayout::default(), HeaderLayout::DESKTOP);
        assert_eq!(
            HeaderLayout::DESKTOP,
            HeaderLayout { search: SearchPlace::Ribbon, report: ReportButton::Labelled, version: VersionPlace::Header }
        );
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.app.header, HeaderLayout::DESKTOP, "a new app has the desktop layout");
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width":1400.0,"height":720}));
        h.frames(3);
        let rect = |name: &str| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{name}"));
        let search = rect("ribbon:search");
        assert!(search.top() >= APP_BAR_HEIGHT, "search is in the ribbon: {search:?}");
        assert_eq!(search.height(), TAB_ROW_HEIGHT - 2.0 * ribbon::CARD_INSET);
        assert_eq!(search.width(), crate::ui_kit::CommandSearch::closed_width(&h.ctx, Some("S")));
        assert!(crate::scenario::rect_of("titlebar:search").is_none());
        let report = rect("titlebar:report");
        // The version owns its text width and twelve points of padding on each side.
        let t = Tokens::get();
        let version = format!("v{}", crate::update::current_version());
        let version = h.ctx.fonts_mut(|f| f.layout_no_wrap(version, FontId::proportional(t.font_small), t.app_bar_text).size().x);
        assert_eq!(
            report.right(),
            1400.0
                - crate::window_chrome::WIDTH
                - ui_kit::app_bar_layout::application::GAP
                - (version + ui_kit::app_bar_layout::application::VERSION_PADDING * 2.0)
                - HEADER_SEARCH_GAP
        );
        assert_eq!(report.height(), app_bar::PILL_HEIGHT);
        assert!(report.width() > 100.0, "Report a bug carries its label: {report:?}");
        assert_eq!(rect("titlebar:preferences").center().x, report.left() - HEADER_SEARCH_GAP * 2.0 - app_bar::ITEM_HEIGHT * 1.5);
        assert!(crate::scenario::handle_at("titlebar:version").is_some(), "the version is in the bar");
        h.step(&json!({"click":{"handle":"appbar:help"}})).unwrap();
        assert!(h.app.help.menu);
        let version = tr!("help.version", version = crate::update::current_version());
        assert!(h.widget("About SolidCraft").is_some());
        assert!(h.widget(&version).is_none(), "the Help menu has no version row");
    }

    /// The alternative header layout: search in the bar just left of Settings, Report a bug as an
    /// icon like Settings and Help, and the version as a Help menu row.
    #[test]
    fn a_host_can_move_search_report_and_version_in_the_header() {
        let mut h = crate::scenario::Harness::new();
        h.app.header = HeaderLayout::COMPACT;
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width":1400.0,"height":720}));
        h.frames(3);
        let rect = |name: &str| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{name}"));
        let (search, prefs) = (rect("titlebar:search"), rect("titlebar:preferences"));
        assert_eq!(search.right(), prefs.left() - HEADER_SEARCH_GAP, "search sits immediately left of Settings");
        assert!(search.bottom() <= APP_BAR_HEIGHT && (search.center().y - prefs.center().y).abs() < 0.5);
        assert_eq!(search.width(), crate::ui_kit::CommandSearch::closed_width(&h.ctx, Some("S")), "the whole field where there is room");
        assert_eq!(rect("ribbon:search"), search, "the one search field is drawn in the bar");
        // Report a bug: an icon the size of Settings and Help, still named for assistive tools.
        let report = rect("titlebar:report");
        assert_eq!(report.size(), vec2(app_bar::PILL_HEIGHT, app_bar::PILL_HEIGHT));
        assert_eq!(
            report.right(),
            1400.0 - crate::window_chrome::WIDTH - ui_kit::app_bar_layout::application::GAP,
            "one gap precedes the window buttons; no room is kept for the version"
        );
        assert_eq!(rect("appbar:help").size(), vec2(app_bar::ITEM_HEIGHT, app_bar::ITEM_HEIGHT));
        assert!(h.widget("Report a bug").is_some(), "the icon keeps its accessible name");
        assert!(crate::scenario::handle_at("titlebar:version").is_none(), "the version left the bar");
        // The ribbon's tabs run to its end.
        let card = rect("ribbon:card");
        assert!(rect("toolbar_tab:MODEL").left() < card.left() + 10.0);
        // Clicking the field opens command search.
        h.step(&json!({"click":{"handle":"titlebar:search"}})).unwrap();
        assert!(h.app.ui.palette_open, "the header field opens search");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.app.ui.palette_open);
        // The version is a Help menu row, right after About.
        h.step(&json!({"click":{"handle":"appbar:help"}})).unwrap();
        assert!(h.app.help.menu);
        let version = tr!("help.version", version = crate::update::current_version());
        let [_, about] = h.widget("About SolidCraft").unwrap();
        let [_, row] = h.widget(&version).expect("the Help menu lists the version");
        let [_, shortcuts] = h.widget("Keyboard Shortcuts").unwrap();
        assert!(about < row && row < shortcuts, "between About and Keyboard Shortcuts");
        h.step(&json!({"widget":version})).unwrap();
        assert!(!h.app.help.menu, "choosing the row closes the menu");
        // In a narrow bar the field folds to its magnifier and still opens search.
        h.call("ui.resize", json!({"width":700.0,"height":720}));
        h.frames(3);
        let search = rect("titlebar:search");
        assert_eq!(search.width(), app_bar::ITEM_HEIGHT);
        assert_eq!(search.right(), rect("titlebar:preferences").left() - HEADER_SEARCH_GAP);
        h.step(&json!({"click":{"handle":"titlebar:search"}})).unwrap();
        assert!(h.app.ui.palette_open, "the magnifier opens search");
    }

    /// macOS keeps room for the traffic lights at the bar's left end in a window, but not in full
    /// screen, where they are in the title bar that slides down from the top of the screen: the
    /// logo starts at the left edge there, as it does on Windows and Linux.
    #[test]
    fn full_screen_bar_has_no_room_for_the_traffic_lights() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let home_left = |h: &mut crate::scenario::Harness, fullscreen: bool| {
            for _ in 0..3 {
                let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() };
                raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().fullscreen = Some(fullscreen);
                let app = &mut h.app;
                h.ctx.run_ui(raw, |ui| app.ui(ui)).textures_delta.clear();
            }
            crate::scenario::rect_of("titlebar:home").unwrap().left()
        };
        let room = crate::window_chrome::TRAFFIC_LIGHTS;
        for traffic_lights in [true, false, true] {
            h.app.integrated_titlebar = traffic_lights;
            let (window, full) = (home_left(&mut h, false), home_left(&mut h, true));
            let expected = if traffic_lights { room } else { 0.0 };
            assert!((window - full - expected).abs() < 0.1, "traffic lights {traffic_lights}: {window} in a window, {full} in full screen");
        }
    }

    /// With native menus the bar keeps its own Settings, so search the host put in the bar sits
    /// just left of it there too.
    #[test]
    fn search_in_the_bar_beside_native_menus() {
        let mut h = crate::scenario::Harness::new();
        h.app.header = HeaderLayout::COMPACT;
        h.app.native_file_menu = true;
        h.app.integrated_titlebar = true;
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1400.0,"height":720}));
        h.frames(3);
        let search = crate::scenario::rect_of("titlebar:search").expect("search in the bar");
        let gear = crate::scenario::rect_of("titlebar:preferences").expect("Settings in the bar");
        assert!(search.bottom() <= APP_BAR_HEIGHT && search.right() <= gear.left(), "{search:?} {gear:?}");
    }

    /// A release candidate's version is wider than a release's: the button moves left for it
    /// instead of lying under it, and where that would crowd out the document tabs the version is
    /// hidden, as on a narrow bar (#5621).
    #[test]
    fn a_longer_version_moves_the_report_button_instead_of_covering_it() {
        use ui_kit::app_bar_layout::application::{GAP, VERSION_PADDING};
        for width in [700.0, 900.0, 1400.0] {
            for captions in [0.0, crate::window_chrome::WIDTH] {
                for version_width in [40.0, 80.0, 160.0] {
                    let g = header_geometry(width, captions, 80.0, version_width, HeaderLayout::DESKTOP).application.unwrap();
                    if let Some(version) = g.version {
                        assert!((version.right - version.left - version_width - VERSION_PADDING * 2.0).abs() < 0.01);
                        assert!((version.left - g.report.right - GAP).abs() < 0.01);
                        assert_eq!(version.right, width - captions - GAP);
                    }
                }
            }
        }
    }

    #[test]
    fn header_report_actual_click_opens_capture_without_changing_healthy_design() {
        for width in [450.0, 700.0, 900.0, 1400.0] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.custom_titlebar = true;
            h.app.run("solid.box", json!({"length":35,"width":12,"height":4})).unwrap();
            h.call("ui.resize", json!({"width":width,"height":720}));
            h.frames(3);
            let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
            if h.widget("Report a bug").is_none() {
                h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
                h.frames(2);
                assert!(crate::scenario::rect_of("menu:appbar:overflow:report").is_some(), "Report is reachable in More at {width}");
            }
            let point = h.widget("Report a bug").expect("bar and overflow buttons retain an accessible name");
            h.step(&json!({"click":point})).unwrap();
            assert!(h.app.issue_report.draft.is_some(), "width {width}: header click must reach the report");
            assert!(crate::issue_report::pending(&h.app));
            assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision));
            captured_frame(&mut h);
            // The report card takes a few frames to reach its full height.
            h.frames(16);
            let close_label = if h.widget("Close draft").is_some() { "Close draft" } else { "Close" };
            // Existing review content scrolls vertically when the window is narrow.
            if width < 700.0 {
                let [x, y] = h.widget(close_label).unwrap();
                h.call("ui.scroll", json!({"x":x,"y":y - 60.0,"delta":-1200}));
                // Let the scroll animation finish before locating the click target.
                h.frames(60);
            }
            h.step(&json!({"widget":close_label})).unwrap();
            assert!(h.app.issue_report.draft.is_none(), "width {width}: review closes through its actual button");
            if crate::scenario::handle_at("tab:home").is_some() {
                h.step(&json!({"click":{"handle":"tab:home"}})).unwrap();
            } else {
                h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
                h.frames(2);
                h.step(&json!({"click":{"handle":"menu:appbar:overflow:home"}})).unwrap();
            }
            assert!(h.app.home.open, "width {width}: Home remains reachable beside Report or through More");
            assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision));
        }
    }

    #[test]
    fn header_report_preserves_new_dimension_draft_and_single_commit() {
        crate::dim_view::cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[20,0]]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.app.cam.target = cad_values::Vec3::new(10.0, 0.0, 0.0);
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        for point in [[0, 0, 0], [20, 0, 0], [10, 5, 0]] {
            h.step(&json!({"click":{"world":point}})).unwrap();
        }
        h.step(&json!({"text":"30 mm"})).unwrap();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision);
        h.step(&json!({"widget":"Report a bug"})).unwrap();
        h.frames(3);
        assert!(h.app.issue_report.draft.is_some() && crate::dim_view::editing());
        captured_frame(&mut h);
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("issue_report_body")));
        h.step(&json!({"text":"Describe this dimension problem."})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(before, (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.revision));
        h.step(&json!({"widget":"Close draft"})).unwrap();
        h.frames(2);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_dim_edit")));
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!crate::dim_view::editing());
        assert_eq!(h.app.session.undo.len(), before.1 + 1);
        assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "30 mm");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before.0);
    }

    /// The perf-big robot (`perf_big_tests::robot`: components placed in components, a few hundred
    /// bodies at 0.05, about 2,160 at 1.0), saved and opened: the assembly the export tests write.
    fn opened_robot(scale: f64) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let mut s = solidcraft_engine::Session::default();
        for (id, p) in crate::perf_big_tests::robot(scale) {
            s.execute(&id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let path = h.dir.join("robot.sc");
        s.execute("file.save", &json!({"path": path.to_string_lossy(), "cache": true})).unwrap();
        h.app.open_path_async(&path.to_string_lossy());
        h.settle();
        assert!(!h.app.session.doc.occurrences.is_empty(), "an assembly: its STEP file places its parts");
        h
    }

    /// The Save dialog answers each of `files` in turn.
    fn answers(h: &mut crate::scenario::Harness, files: &[&std::path::Path]) {
        let queue = std::cell::RefCell::new(files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<std::collections::VecDeque<_>>());
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(queue.borrow_mut().pop_front()))));
    }

    /// Frames until the export asked for runs on the file worker, held at the test's gate.
    fn held_export(h: &mut crate::scenario::Harness, started: &std::sync::mpsc::Receiver<std::thread::ThreadId>) {
        for _ in 0..20 {
            if h.app.file_load.busy() && h.app.file_load.queued_requests().is_empty() {
                break;
            }
            h.frame();
        }
        let worker = started.recv_timeout(std::time::Duration::from_secs(60)).expect("the export runs on the file worker");
        assert_ne!(worker, std::thread::current().id());
    }

    /// File › Export as main ran it: `file.export` on the window, then its status line.
    fn export_on_the_window(h: &mut crate::scenario::Harness, path: &str) {
        let params = json!({"path": path, "hierarchy": h.app.preferences.glb_export_hierarchy});
        match h.app.run("file.export", params) {
            Ok(result) => exported(&mut h.app, path, &result, false),
            Err(e) => h.app.set_status(e, true),
        }
    }

    /// What an export left said: the status line, Messages and the design's last log line.
    type Told = (Option<(String, bool)>, Vec<(String, bool)>, Option<String>);
    fn told(h: &crate::scenario::Harness) -> Told {
        let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
        (status, h.app.messages.iter().map(|m| (m.text.clone(), m.error)).collect(), h.app.session.log.last().cloned())
    }

    /// File › Export STEP of an assembly is written on the file worker (#29139): the window goes on
    /// drawing while the worker is held, and the file is then the one main wrote on the window, byte
    /// for byte, with the same status line, Messages and log line.
    #[test]
    fn file_menu_export_is_written_off_the_window_as_the_window_wrote_it() {
        let mut h = opened_robot(0.05);
        let file = h.dir.join("robot.step");
        answers(&mut h, &[file.as_path()]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        h.app.messages.clear();
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        h.frames(3);
        assert!(h.app.file_load.busy() && !file.exists(), "the window draws while the file is still to be written");
        release.send(()).unwrap();
        h.settle();
        let written = std::fs::read(&file).unwrap();
        assert!(written.starts_with(b"ISO-10303-21;"));
        let ours = told(&h);
        assert!(ours.0.as_ref().is_some_and(|(line, error)| line.starts_with("Exported ") && !error), "{ours:?}");

        h.app.messages.clear();
        export_on_the_window(&mut h, &file.to_string_lossy());
        h.settle();
        assert_eq!(std::fs::read(&file).unwrap(), written, "the bytes main wrote on the window");
        assert_eq!(told(&h), ours);
    }

    /// A part turning on a grounded one, with no effort or velocity given for its joint: a robot
    /// whose URDF has something to warn about. The exports go to the folder returned.
    fn jointed_pair(h: &mut crate::scenario::Harness) -> std::path::PathBuf {
        for (name, x) in [("H", 0), ("A", 20)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let (a, b) = (json!({"occurrence": "H:1", "face": [5, 5, 10]}), json!({"occurrence": "A:1", "face": [25, 5, 0]}));
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": b, "name": "Hinge"})).unwrap();
        let out = h.dir.join("robots");
        std::fs::create_dir_all(&out).unwrap();
        out
    }

    /// The Export button of Export SDF Model (`sdf`) or of Export URDF with Options, the file
    /// chosen being `file`, until the export is held on the file worker. Sending lets it go on.
    fn held_robot_export(h: &mut crate::scenario::Harness, file: &std::path::Path, sdf: bool) -> std::sync::mpsc::Sender<()> {
        answers(h, &[file]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        h.app.messages.clear();
        if sdf {
            crate::dialogs_sdf::run(&mut h.app, &crate::dialogs_sdf::SdfExport::default()).unwrap();
        } else {
            crate::dialogs_urdf::run(&mut h.app, &crate::dialogs_urdf::UrdfExport::default()).unwrap();
        }
        held_export(h, &started);
        release
    }

    /// Export URDF with Options and Export SDF Model are written on the file worker as File ›
    /// Export is (#39406): the window goes on drawing meanwhile, and the file, the status line,
    /// Messages and the log line are those of the same command run on the window.
    #[test]
    fn urdf_with_options_and_sdf_are_written_off_the_window_as_the_window_wrote_them() {
        let mut h = crate::scenario::Harness::new();
        let out = jointed_pair(&mut h);
        let folder = out.join("Robot");
        for (chosen, written, sdf) in [("arm.urdf", out.join("arm.urdf"), false), ("Robot.sdf", folder.join("model.sdf"), true)] {
            let file = out.join(chosen);
            let release = held_robot_export(&mut h, &file, sdf);
            h.frames(3);
            assert!(h.app.file_load.busy() && !written.exists(), "{chosen}: the window draws while the file is still to be written");
            release.send(()).unwrap();
            h.settle();
            let bytes = std::fs::read(&written).unwrap();
            let ours = told(&h);
            let (line, error) = ours.0.clone().expect("a status line");
            if sdf {
                // The folder made, not the name typed.
                assert!(line.contains(&*folder.to_string_lossy()) && !line.contains(chosen) && !error, "{line}");
            } else {
                assert!(line.starts_with("Exported ") && error, "a warning: {line}");
                assert!(h.app.session.log.iter().any(|l| l.starts_with("URDF: joint effort")), "each warning in the output");
            }

            h.app.messages.clear();
            let path = file.to_string_lossy().into_owned();
            if sdf {
                let params = crate::dialogs_sdf::params(&crate::dialogs_sdf::SdfExport::default(), &path);
                let result = h.app.run("file.export", params).unwrap();
                exported(&mut h.app, &folder.to_string_lossy(), &result, false);
            } else {
                let params = crate::dialogs_urdf::params(&crate::dialogs_urdf::UrdfExport::default(), &path).unwrap();
                let result = h.app.run("file.export", params).unwrap();
                crate::dialogs_urdf::report(&mut h.app, &path, &result);
            }
            h.settle();
            assert_eq!(std::fs::read(&written).unwrap(), bytes, "{chosen}: the bytes written on the window");
            assert_eq!(told(&h), ours, "{chosen}");
        }
    }

    /// Cancel stops both as it stops File › Export: nothing is written and nothing says it was.
    #[test]
    fn cancelling_urdf_with_options_or_sdf_writes_nothing() {
        let mut h = crate::scenario::Harness::new();
        let out = jointed_pair(&mut h);
        for (chosen, sdf) in [("arm.urdf", false), ("Robot", true)] {
            let release = held_robot_export(&mut h, &out.join(chosen), sdf);
            h.app.file_load.cancel();
            release.send(()).unwrap();
            h.settle();
            assert!(h.app.file_load.idle());
            assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "{chosen}: nothing written");
            assert!(!h.app.messages.iter().any(|m| m.text.starts_with("Exported ")), "{chosen}");
        }
    }

    /// A second export asked for while the first is written waits its turn and is written after it;
    /// one that fails says on the status line, in Messages and in the log what main said (#29139).
    #[test]
    fn a_second_export_waits_its_turn_and_a_failure_is_said_as_before() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        let (first, second) = (h.dir.join("a").join("part.step"), h.dir.join("b").join("part.step"));
        for file in [&first, &second] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let not_a_folder = h.dir.join("not-a-folder");
        std::fs::write(&not_a_folder, b"a file").unwrap();
        let refused = not_a_folder.join("part.step");
        answers(&mut h, &[first.as_path(), second.as_path(), refused.as_path()]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        export(&mut h.app, "step");
        for _ in 0..20 {
            if !h.app.file_load.queued_requests().is_empty() {
                break;
            }
            h.frame();
        }
        assert_eq!(h.app.file_load.queued_requests().len(), 1, "the second waits for the first");
        assert!(!first.exists() && !second.exists());
        release.send(()).unwrap();
        h.settle();
        assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(&second).unwrap(), "both written, one after the other");

        h.app.messages.clear();
        export(&mut h.app, "step");
        h.frames(3);
        h.settle();
        let ours = told(&h);
        assert!(ours.0.as_ref().is_some_and(|(_, error)| *error), "{ours:?}");
        h.app.messages.clear();
        export_on_the_window(&mut h, &refused.to_string_lossy());
        assert_eq!(told(&h), ours);
        assert!(!refused.exists());
    }

    /// Two designs in tabs, a box each, the first one shown. `pmi` says which of them has a datum.
    fn two_designs(h: &mut crate::scenario::Harness, pmi: [bool; 2]) {
        h.app.home.open = false;
        for (i, datum) in pmi.into_iter().enumerate() {
            if i > 0 {
                crate::documents::new_tab(&mut h.app);
            }
            h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
            if datum {
                let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
                h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [20, 15, 0]}, "at": [0, -10]})).unwrap();
            }
            assert_eq!(h.app.session.doc.annotations.has_pmi(), datum);
        }
        crate::documents::switch(&mut h.app, 0);
        h.settle();
        assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 0));
    }

    /// File › Export STEP of the design shown to `file`, held on the file worker until sent to.
    fn held_step(h: &mut crate::scenario::Harness, file: &std::path::Path) -> std::sync::mpsc::Sender<()> {
        answers(h, &[file]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(h, &started);
        release
    }

    /// An export that ends while another design is shown is still said for its own (#40098): its log
    /// lines, written or refused, go to the design exported, and STEP's status line says GD&T was
    /// left out when that design has some, whatever the one shown has.
    #[test]
    fn an_export_that_ends_behind_another_tab_is_said_for_the_design_exported() {
        for pmi in [[true, false], [false, true]] {
            let mut h = crate::scenario::Harness::new();
            two_designs(&mut h, pmi);
            let not_a_folder = h.dir.join("not-a-folder");
            std::fs::write(&not_a_folder, b"a file").unwrap();
            let (written, refused) = (h.dir.join("behind.step"), not_a_folder.join("part.step"));
            for (file, on_the_window) in [(&written, h.dir.join("shown.step")), (&refused, refused.clone())] {
                // The lines of the same export run on the window, with its design shown.
                let start = h.app.session.log.len();
                export_on_the_window(&mut h, &on_the_window.to_string_lossy());
                let lines = h.app.session.log[start..].to_vec();
                assert!(!lines.is_empty());

                let release = held_step(&mut h, file);
                crate::documents::switch(&mut h.app, 1);
                h.frames(3);
                assert!(h.app.docs.active == 1 && h.app.file_load.busy(), "the other design is shown while the export runs");
                let shown = h.app.session.log.clone();
                let start = h.app.docs.slot(0).unwrap().session.log.len();
                release.send(()).unwrap();
                h.settle();
                assert_eq!(h.app.session.log, shown, "{pmi:?}: nothing in the log of the design shown");
                assert_eq!(h.app.docs.slot(0).unwrap().session.log[start..], lines[..], "{pmi:?}: the design exported has its lines");
                let (status, _, error) = h.app.status.clone().expect("a status line");
                if file == &written {
                    assert!(written.is_file() && status.starts_with("Exported ") && !error, "{status}");
                    let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
                    assert_eq!(status.contains(tr!(language, "ui.exported_without_pmi")), pmi[0], "{pmi:?}: {status}");
                } else {
                    assert!(error, "{status}");
                }
                crate::documents::switch(&mut h.app, 0);
                h.settle();
            }
        }
    }

    /// The tab closed while its design is exported (#40098): the file is written and said, with the
    /// GD&T it leaves out, and the design still open gets none of the log lines.
    #[test]
    fn an_export_whose_tab_is_closed_is_written_and_leaves_the_other_design_alone() {
        let mut h = crate::scenario::Harness::new();
        two_designs(&mut h, [true, false]);
        let file = h.dir.join("closed.step");
        let release = held_step(&mut h, &file);
        crate::documents::switch(&mut h.app, 1);
        crate::documents::close(&mut h.app, 0, true);
        h.frames(3);
        assert!(h.app.docs.count() == 1 && h.app.file_load.busy() && !file.exists());
        let shown = h.app.session.log.clone();
        release.send(()).unwrap();
        h.settle();
        assert!(std::fs::read(&file).unwrap().starts_with(b"ISO-10303-21;"));
        assert_eq!(h.app.session.log, shown);
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        assert!(status.starts_with("Exported ") && status.contains(tr!(language, "ui.exported_without_pmi")), "{status}");
    }

    /// Quitting while File › Export is still being written waits for the file, and for one queued
    /// behind it: the app ending would leave neither. Cancelling lets the app close at once.
    #[test]
    fn quitting_waits_for_an_export_still_being_written() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.run("file.save_as", json!({"path": h.dir.join("part.sc").to_string_lossy()})).unwrap();
        let (first, second, third) = (h.dir.join("first.step"), h.dir.join("second.step"), h.dir.join("third.step"));
        answers(&mut h, &[first.as_path(), second.as_path(), third.as_path()]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        export(&mut h.app, "step");
        for _ in 0..20 {
            if !h.app.file_load.queued_requests().is_empty() {
                break;
            }
            h.frame();
        }
        assert_eq!(h.app.file_load.queued_requests().len(), 1, "the second waits for the first");
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(h.app.quit_requested, "a saved design has nothing to ask about");
        assert!(!h.app.ready_to_quit(), "the export is still to be written");
        release.send(()).unwrap();
        quits_in_time(&mut h);
        assert!(first.exists() && second.exists(), "both are on disk before the app may close");

        // The same quit again (the app that is closing takes no new export).
        h.app.quit_requested = false;
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(h.app.quit_requested && !h.app.ready_to_quit(), "the export is still to be written");
        h.app.file_load.cancel();
        quits_in_time(&mut h);
        drop(release);
    }

    /// The window stays up while quitting waits for an export. It takes no edit then, also with
    /// "Wait for files to open" off: the app closes without asking again, so the edit would be lost.
    #[test]
    fn a_window_waiting_to_quit_for_an_export_takes_no_edit() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.file_operations_wait = false;
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.run("file.save_as", json!({"path": h.dir.join("part.sc").to_string_lossy()})).unwrap();
        let out = h.dir.join("out.step");
        answers(&mut h, &[out.as_path()]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).is_err(), "the edit would be lost");
        assert!(!h.app.session.is_dirty(), "nothing changed");
        release.send(()).unwrap();
        quits_in_time(&mut h);
        assert!(out.exists());
    }

    /// A held File › Export of a saved design: the app, the file it is to write and the worker's
    /// release.
    fn held_step_export() -> (crate::scenario::Harness, std::path::PathBuf, std::sync::mpsc::Sender<()>) {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.run("file.save_as", json!({"path": h.dir.join("part.sc").to_string_lossy()})).unwrap();
        let out = h.dir.join("out.step");
        answers(&mut h, &[out.as_path()]);
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        export(&mut h.app, "step");
        held_export(&mut h, &started);
        (h, out, release)
    }

    /// A close the host forces, such as a system shutdown or a lost graphics device, does not wait
    /// for an export: unsaved changes are kept on the way out, while there is still time.
    #[test]
    fn a_close_nobody_chose_does_not_wait_for_an_export() {
        let (mut h, _out, release) = held_step_export();
        h.app.quit_requested = true;
        crate::view_memory::wait_for_pending().unwrap();
        assert!(h.app.ready_to_quit(), "a forced close goes at once");
        drop(release);
    }

    /// The same when it comes while a quit the person chose is waiting.
    #[test]
    fn a_forced_close_ends_a_quit_that_waits_for_an_export() {
        let (mut h, _out, release) = held_step_export();
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(!h.app.ready_to_quit(), "the chosen quit waits");
        h.app.force_close();
        assert!(h.app.ready_to_quit(), "the forced close does not");
        drop(release);
    }

    /// A clean view shows the export quitting waits for: in the operations panel, or on the card
    /// where that panel is off, whose Cancel Escape is; it leaves the clean view as it is then.
    #[test]
    fn a_clean_view_shows_the_export_quitting_waits_for() {
        let (mut h, out, release) = held_step_export();
        h.app.home.open = false;
        h.app.run("tab.window.clean", json!({"window": 0, "on": true})).unwrap();
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(!h.app.ready_to_quit(), "the export is still to be written");
        assert!(h.app.operations.rect.is_some() && h.widget("Cancel").is_none(), "the panel shows it, and no card says it twice");
        h.app.preferences.operations_panel = false;
        h.frames(3);
        assert!(h.app.operations.rect.is_none());
        assert!(crate::view_windows::is_clean(&h.app) && h.widget("Cancel").is_some(), "the card says what the window waits for");
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(crate::view_windows::is_clean(&h.app), "Escape went to the card");
        quits_in_time(&mut h);
        drop(release);
        assert!(!out.exists(), "the export was cancelled");
    }

    /// The question about programs at work comes once the export is written: asked before, Escape
    /// answered it and cancelled the export, and End them and quit ended them while the file was
    /// still being written.
    #[test]
    fn quitting_asks_about_programs_at_work_after_the_export() {
        use crate::update::{at_quit, others};
        let (mut h, out, release) = held_step_export();
        h.app.home.open = false;
        at_quit::set_root(&mut h.app, Some(h.dir.join("installed")));
        crate::documents::request_quit(&mut h.app);
        h.frames(3);
        crate::view_memory::wait_for_pending().unwrap();
        let at_work =
            others::Other { pid: u32::MAX - 13, role: others::Role::Background, counted: true, launcher: false, started_by: None, busy: true };
        let found = || Some(others::AtQuit { end: Vec::new(), ask: vec![at_work.clone()] });
        at_quit::decide(&mut h.app, found());
        h.frames(2);
        assert!(!at_quit::asking(&h.app) && !h.app.ready_to_quit(), "the export comes first");
        assert!(at_quit::take_ending(&mut h.app).is_none(), "nothing is ended meanwhile");
        release.send(()).unwrap();
        quits_in_time(&mut h);
        assert!(out.exists());
        at_quit::decide(&mut h.app, found());
        h.frames(2);
        assert!(at_quit::asking(&h.app) && !h.app.ready_to_quit(), "now it is asked");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.ready_to_quit() && at_quit::take_ending(&mut h.app).is_none(), "Escape leaves them running");
        assert!(out.exists());
    }

    /// Frames until the app may close.
    fn quits_in_time(h: &mut crate::scenario::Harness) {
        let began = std::time::Instant::now();
        while !h.app.ready_to_quit() {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "the app never became ready to quit");
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The bench of #29139 (`--include-ignored`, `profiling` build): how long File › Export STEP of
    /// the perf-big robot holds the window, main's path (`file.export` run on the window: the whole
    /// export) against this one (the longest frame from the menu's pick until the file is said),
    /// alternated, with the time until the file is said. Both files are compared byte for byte.
    /// `SOLIDCRAFT_EXPORT_BENCH_SCALE` (1.0: about 2,160 bodies) and `SOLIDCRAFT_EXPORT_BENCH_ROUNDS` (3).
    #[test]
    #[ignore = "a benchmark: the window held by File › Export STEP, main against head"]
    fn bench_file_menu_export_holds_the_window() {
        fn median(mut v: Vec<f64>) -> f64 {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        }
        let var = |name: &str, default: f64| solidcraft_engine::geom::env::var(name).and_then(|v| v.parse::<f64>().ok()).unwrap_or(default);
        let (scale, rounds) = (var("EXPORT_BENCH_SCALE", 1.0), (var("EXPORT_BENCH_ROUNDS", 3.0) as usize).max(1));
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        let began = std::time::Instant::now();
        let mut h = opened_robot(scale);
        let bodies = h.app.session.world_state().map(|w| w.bodies.len()).unwrap_or(0);
        eprintln!("EXPORT_BENCH robot scale={scale} bodies={bodies} built_and_opened_ms={:.0}", ms(began));
        let (main_file, head_file) = (h.dir.join("main").join("robot.step"), h.dir.join("head").join("robot.step"));
        for file in [&main_file, &head_file] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let chosen = head_file.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        // A frame with nothing to do, for scale: the longest of 20.
        let mut idle: f64 = 0.0;
        for _ in 0..20 {
            let t = std::time::Instant::now();
            h.frame();
            idle = idle.max(ms(t));
        }
        let (mut main_held, mut head_held, mut head_total) = (Vec::new(), Vec::new(), Vec::new());
        for round in 0..rounds {
            let _ = std::fs::remove_file(&main_file);
            let t = std::time::Instant::now();
            export_on_the_window(&mut h, &main_file.to_string_lossy());
            let main = ms(t);
            assert!(main_file.is_file(), "main's export wrote its file");
            h.settle();

            let _ = std::fs::remove_file(&head_file);
            let t = std::time::Instant::now();
            export(&mut h.app, "step");
            let (mut longest, mut frames) = (ms(t), 0);
            loop {
                if h.app.file_load.idle() && head_file.is_file() {
                    break;
                }
                assert!(t.elapsed() < std::time::Duration::from_secs(900), "the export never finished");
                let frame = std::time::Instant::now();
                h.frame();
                longest = longest.max(ms(frame));
                frames += 1;
            }
            let total = ms(t);
            assert_eq!(std::fs::read(&main_file).unwrap(), std::fs::read(&head_file).unwrap(), "the same file");
            eprintln!("EXPORT_BENCH round={round} main_held_ms={main:.1} head_held_ms={longest:.1} head_total_ms={total:.1} frames={frames}");
            main_held.push(main);
            head_held.push(longest);
            head_total.push(total);
            h.settle();
        }
        eprintln!(
            "EXPORT_BENCH median rounds={rounds} main_held_ms={:.1} (main's total too) head_held_ms={:.1} head_total_ms={:.1} idle_frame_ms={idle:.1}",
            median(main_held),
            median(head_held),
            median(head_total)
        );
    }
}

#[cfg(test)]
mod home_tests {
    use super::*;

    /// Home hides the design: its Undo and Redo buttons, the File menu's Insert, Save
    /// and Export, and CAD keyboard shortcuts leave it alone. File-view Save shortcuts
    /// have their own regression coverage; viewport actions work again after returning.
    #[test]
    fn design_actions_are_off_on_home() {
        // A design with history both ways, a selection and unsaved changes, behind Home.
        let on_home = || {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Main"})).unwrap();
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap();
            h.app.run("edit.undo", json!({})).unwrap();
            h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Main".into() }];
            let rev = h.app.session.revision;
            h.app.home.show(rev);
            h.frames(2);
            h
        };
        let mut h = on_home();
        assert!(!design_shown(&h.app));
        // Everything an action could change: the design, its history and file, files written,
        // the selection and visibility, and whether it left Home or opened a tool, dialog or the command box.
        let state = |h: &crate::scenario::Harness| {
            let files = std::fs::read_dir(&h.dir).map_or(0, |d| d.count());
            let doc = serde_json::to_value(&*h.app.session.doc).unwrap();
            let busy = (h.app.tool.is_some(), h.app.dialog.is_some(), h.app.ui.palette_open);
            (
                doc,
                h.app.session.undo.len(),
                h.app.session.redo.len(),
                h.app.session.path.clone(),
                files,
                h.app.session.selection.clone(),
                h.app.session.visibility.hidden_bodies.clone(),
                h.app.home.open,
                busy,
            )
        };
        let click = |h: &mut crate::scenario::Harness, handle: &str| {
            let at = crate::scenario::handle_at(handle).unwrap();
            h.call("ui.click", json!({"x": at.x, "y": at.y}));
        };
        let mut actions: Vec<(String, Box<dyn Fn(&mut crate::scenario::Harness)>)> = Vec::new();
        for icon in ["undo", "redo"] {
            actions.push((format!("{icon} button"), Box::new(move |h| click(h, &format!("appbar:{icon}")))));
        }
        for (key, cmd) in [("Z", true), ("Y", true), ("Delete", false), ("V", false), ("E", false), ("S", false)] {
            let name = if cmd { format!("Ctrl+{key}") } else { key.to_string() };
            actions.push((name, Box::new(move |h| drop(h.call("ui.key", json!({"key": key, "cmd": cmd}))))));
        }
        for item in ["Insert STEP…", "Insert Mesh…", "Save", "Save As…", "Export STL…", "Export STEP…", "Export 3MF…", "Export OBJ…", "Export URDF…"]
        {
            actions.push((
                format!("File › {item}"),
                Box::new(move |h| {
                    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_file_menu"), false));
                    click(h, "appbar:folder");
                    // A same-named File navigation action is now present: target the menu row explicitly.
                    if let Some(at) = crate::scenario::handle_at(&format!("menu:{item}")) {
                        h.call("ui.click", json!({"x":at.x,"y":at.y}));
                    }
                }),
            ));
        }
        // Each action on its own design, so one cannot hide another.
        let mut acted = Vec::new();
        for (name, act) in &actions {
            let mut h = on_home();
            let before = state(&h);
            act(&mut h);
            h.settle();
            if state(&h) != before {
                acted.push(name.clone());
            }
        }
        assert!(acted.is_empty(), "these acted on the hidden design from Home: {acted:?}");

        h.app.home.open = false;
        h.frames(2);
        let at = crate::scenario::handle_at("appbar:redo").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert_eq!(h.app.session.redo.len(), 0, "Redo works once Home is closed");
        h.call("ui.key", json!({"key": "Z", "cmd": true}));
        h.settle();
        assert_eq!(h.app.session.redo.len(), 1, "Ctrl+Z works once Home is closed");
        h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_file_menu"), false));
        click(&mut h, "appbar:file");
        h.step(&json!({"widget": "Save"})).unwrap();
        h.settle();
        assert!(h.app.session.path.is_some() && !h.app.session.is_dirty(), "the design saves once Home is closed");
    }

    /// File › Export URDF… writes the robot description and its meshes next to the picked file.
    #[test]
    fn file_menu_exports_a_urdf() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_file_menu"), false));
        let at = crate::scenario::handle_at("appbar:folder").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Simulation & Robotics"}})).unwrap();
        h.step(&json!({"widget": "URDF…"})).unwrap();
        h.settle();
        let files: Vec<String> = std::fs::read_dir(&h.dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(files.iter().any(|f| f.ends_with(".urdf")) && files.iter().any(|f| f.ends_with("-base.stl")), "{files:?}");
    }

    /// The disabled buttons' tooltip is translated in every catalog (not English fallback).
    #[test]
    fn needs_design_tooltip_is_translated() {
        crate::i18n::install();
        let english = solidcraft_ui_text::Locale::for_language("en").text("ui.needs_design");
        assert!(english.contains("{command}"));
        for catalog in crate::i18n::LOCALES.iter().filter(|c| !matches!(c.id, "en" | "en-GB")) {
            let text = solidcraft_ui_text::Locale::for_language(catalog.id).text("ui.needs_design");
            assert!(text != english && text.contains("{command}"), "{} must translate ui.needs_design", catalog.id);
        }
    }
}

#[cfg(test)]
mod dropdown_tests {
    use super::*;

    /// A command dragged out of the drop-down, list or grid, and dropped on the ribbon (on a
    /// button, the panel's label or its free space) is pinned there, in both layouts and with
    /// pinned commands left out of the menus.
    #[test]
    fn a_command_dragged_from_the_drop_down_onto_the_ribbon_is_pinned() {
        for (mode, labels) in
            [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked].into_iter().flat_map(|m| [(m, true), (m, false)])
        {
            for grid in [false, true] {
                for target in ["button", "label", "free"] {
                    let mut h = crate::scenario::Harness::new();
                    h.app.home.open = false;
                    h.call("ui.set", json!({"layout":mode}));
                    h.call("ui.resize", json!({"width":1600,"height":1000}));
                    h.app.preferences.ribbon_labels = labels;
                    h.app.preferences.ribbon_icon_grid = grid;
                    h.app.preferences.ribbon_menus_skip_pinned = true;
                    h.frames(4);
                    let label = crate::scenario::handle_at("panel:MODEL:CREATE").unwrap();
                    let panel = crate::scenario::rect_of("panel:MODEL:CREATE").unwrap();
                    let to = match target {
                        "button" => crate::scenario::handle_at("button:solid.revolve").unwrap(),
                        "label" => label,
                        _ => pos2(panel.right() - 3.0, label.y - 30.0),
                    };
                    h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
                    h.frames(4);
                    // Slowly, as a hand drags: long enough for tooltips to show on the way.
                    let from = crate::scenario::handle_at("dropdown:solid.box").unwrap();
                    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 60, "hold_end": 60}));
                    h.frames(4);
                    let why = format!("{mode:?}, labels {labels}, grid {grid}, onto the {target}");
                    assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_some(), "{why}: pinned");
                    assert!(h.app.session.doc.features.is_empty(), "{why}: not run");
                }
            }
        }
    }

    #[test]
    fn sketch_create_overflow_drag_pins_without_starting_the_command() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let width = [600, 500, 400, 300, 220].into_iter().find(|width| {
            h.call("ui.resize", json!({"width":width,"height":2400}));
            h.frames(3);
            crate::scenario::rect_of("panel:SKETCH:CREATE").is_none() && crate::scenario::rect_of("toolbar:overflow").is_some()
        });
        assert!(width.is_some(), "Create is folded into overflow");
        // The overflow opens beneath its compact button and covers the lower group labels.
        // Drop on the exposed top of Finish instead, as a pointer user can.
        let finish = crate::scenario::rect_of("button:sketch.finish").unwrap();
        let to = finish.center_top() + vec2(0.0, Tokens::get().space_4);
        let target_layer = h.ctx.layer_id_at(to).expect("the visible ribbon drop target has a layer");
        let (commands, _) = crate::workspace::layout("SKETCH", "CREATE", &solidcraft_engine_app::command_specs()).unwrap();
        let definitions = command_menu_items(&h.app, "SKETCH", "CREATE", &commands);
        let family = definitions.iter().find(|item| item.enabled && !item.children.is_empty()).unwrap();
        let command = family.children.iter().find(|item| item.enabled && item.draggable && item.children.is_empty()).unwrap().id.clone();
        assert_ne!(crate::toolbar_custom::pinned_on(&h.app, "SKETCH", &command), Some("FINISH SKETCH"));
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":{"handle":"toolbar:overflow"}})).unwrap();
        // Enter Create, then its first family without leaving the pointer over an overlapping opener.
        for key in ["Home", "ArrowRight", "Home", "ArrowRight"] {
            h.step(&json!({"key":key})).unwrap();
        }
        h.frames(4);
        let row_id = egui::Id::unique("dropdown_row").with(command.as_str());
        let row = h.ctx.read_response(row_id).unwrap();
        assert_eq!(row.interact_rect, row.rect, "the first command is fully exposed");
        let from = row.rect.center();
        assert_eq!(h.ctx.layer_id_at(from), Some(row.layer_id), "the command owns its pointer target");
        h.frame_with(vec![egui::Event::PointerMoved(from)]);
        h.frame_with(crate::test_support::pointer(from, true));
        let start = from + vec2(0.0, -12.0);
        h.frame_with(vec![egui::Event::PointerMoved(start)]);
        let payload = egui::DragAndDrop::payload::<ui_kit::ReorderPayload<String>>(&h.ctx).expect("overflow starts a command drag");
        assert_eq!((payload.id.as_str(), payload.from_menu), (command.as_str(), true));
        for step in 1..=20 {
            h.frame_with(vec![egui::Event::PointerMoved(start + (to - start) * (step as f32 / 20.0))]);
        }
        assert_eq!(h.ctx.layer_id_at(to), Some(target_layer), "the ribbon drop target stays exposed rather than covered by a flipped flyout");
        h.frame_with(crate::test_support::pointer(to, false));
        h.frames(3);
        assert_eq!(
            crate::toolbar_custom::pinned_on(&h.app, "SKETCH", &command),
            Some("FINISH SKETCH"),
            "{command} is pinned in the actual drop target, from={from:?}, to={to:?}, panels={:?}",
            h.app.toolbar_custom.panels
        );
        assert_eq!(h.app.session.doc.to_json(), before, "dragging does not execute the command");
        assert!(h.app.tool.is_none());
    }

    /// #5080: a command dragged to another place in its drop-down (list or grid) goes there,
    /// a marker showing where while dragging; the order stays after a restart, and dropped on
    /// itself nothing changes. It is not pinned.
    #[test]
    fn a_command_dragged_inside_its_drop_down_moves_there() {
        for grid in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.app.preferences.ribbon_icon_grid = grid;
            let order = |h: &mut crate::scenario::Harness| {
                h.frames(4);
                h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
                h.frames(4);
                let mut rows = crate::scenario::handles("dropdown:");
                rows.sort_by_key(|(_, at)| (at.y.round() as i32, at.x.round() as i32));
                rows.into_iter().map(|(id, _)| id.trim_start_matches("dropdown:").to_string()).collect::<Vec<_>>()
            };
            let before = order(&mut h);
            let at_box = crate::scenario::handle_at("dropdown:solid.box").unwrap();
            // The near side of Box: its left in the grid, its top in the list.
            let to = if grid {
                at_box - vec2(ui_kit::Menu::GRID_CELL / 4.0, 0.0)
            } else {
                at_box - vec2(0.0, (Tokens::get().control_height + Tokens::get().space_2) / 4.0)
            };
            let from = crate::scenario::handle_at("dropdown:solid.sphere").unwrap();
            h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 30, "hold_end": 10}));
            h.frames(4);
            h.step(&json!({"key":"Escape"})).unwrap();
            let after = order(&mut h);
            h.step(&json!({"key":"Escape"})).unwrap();
            let pos = |v: &[String], id: &str| v.iter().position(|x| x == id).unwrap();
            assert_eq!(pos(&after, "solid.sphere") + 1, pos(&after, "solid.box"), "grid {grid}: Sphere now before Box: {after:?}");
            assert_eq!(after.len(), before.len());
            assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.sphere").is_none(), "grid {grid}: not pinned");
            h.step(&json!({"restart":"close"})).unwrap();
            h.app.home.open = false;
            h.app.preferences.ribbon_icon_grid = grid;
            assert_eq!(order(&mut h), after, "grid {grid}: kept after a restart");
        }
    }

    /// Sketch › Modify groups the three chamfer modes in one Chamfer submenu; each mode opens
    /// its dialog from there, in the list and in the grid (#10180).
    #[test]
    fn sketch_chamfer_submenu_opens_each_mode() {
        for grid in [false, true] {
            for id in SKETCH_CHAMFERS {
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                h.app.preferences.ribbon_icon_grid = grid;
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.frames(4);
                h.step(&json!({"click":{"handle":"panel:SKETCH:MODIFY"}})).unwrap();
                h.frames(4);
                if grid {
                    // The grid shows every mode under the Chamfer heading, as it shows families.
                    assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_some(), "{id} is an icon of the grid");
                } else {
                    assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_none(), "{id} is inside the submenu, not a top row");
                    h.step(&json!({"click":{"handle":"modify_family:Chamfer"}})).unwrap();
                    h.frames(4);
                }
                h.step(&json!({"click":{"handle":format!("dropdown:{id}")}})).unwrap();
                let command = h.app.dialog.as_ref().and_then(|d| match &d.kind {
                    crate::dialogs::Kind::SketchModify(kind) => Some(crate::sketch_modify_ui::command(kind)),
                    _ => None,
                });
                assert_eq!(command, Some(*id));
            }
        }
    }

    /// The Chamfer row is reached with the arrow keys like any other row, Right opens it and
    /// Enter starts its first mode.
    #[test]
    fn sketch_chamfer_family_is_reachable_by_keyboard() {
        for grid in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.ribbon_icon_grid = grid;
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.frames(4);
            let (commands, _) = crate::workspace::layout("SKETCH", "MODIFY", &solidcraft_engine_app::command_specs()).unwrap();
            let items = command_menu_items(&h.app, "SKETCH", "MODIFY", &commands);
            let usable: Vec<_> = items.iter().filter(|item| item.enabled && !item.is_sep() && !item.is_heading()).collect();
            let at = usable.iter().position(|item| item.id == "sketch_chamfer_family").expect("Chamfer is a usable row");
            h.step(&json!({"click":{"handle":"panel:SKETCH:MODIFY"}})).unwrap();
            h.frames(4);
            if grid {
                // In the grid each mode is an icon: Right steps through the enabled icons in order.
                let enabled: Vec<_> = items
                    .iter()
                    .flat_map(|item| if item.children.is_empty() { vec![item] } else { item.children.iter().collect() })
                    .filter(|item| item.enabled && !item.is_sep() && !item.is_heading())
                    .collect();
                let at = enabled.iter().position(|item| item.id == SKETCH_CHAMFERS[0]).expect("the first mode is an icon");
                for _ in 0..=at {
                    h.step(&json!({"key":"ArrowRight"})).unwrap();
                }
                h.frames(2);
                let hot: Vec<String> = crate::scenario::handles("dropdown_hot:").into_iter().map(|(id, _)| id).collect();
                assert_eq!(hot, [format!("dropdown_hot:{}", SKETCH_CHAMFERS[0])], "Right reaches the first mode");
                h.step(&json!({"key":"Enter"})).unwrap();
                let command = h.app.dialog.as_ref().and_then(|d| match &d.kind {
                    crate::dialogs::Kind::SketchModify(kind) => Some(crate::sketch_modify_ui::command(kind)),
                    _ => None,
                });
                assert_eq!(command, Some(SKETCH_CHAMFERS[0]), "Enter starts the focused icon's mode");
                continue;
            }
            h.step(&json!({"key":"Home"})).unwrap();
            for _ in 0..at {
                h.step(&json!({"key":"ArrowDown"})).unwrap();
            }
            h.step(&json!({"key":"ArrowRight"})).unwrap();
            h.frames(2);
            assert!(crate::scenario::handle_at("dropdown:sketch.chamfer.equal_distance").is_some(), "Right opens the Chamfer submenu");
            h.step(&json!({"key":"Enter"})).unwrap();
            let command = h.app.dialog.as_ref().and_then(|d| match &d.kind {
                crate::dialogs::Kind::SketchModify(kind) => Some(crate::sketch_modify_ui::command(kind)),
                _ => None,
            });
            assert_eq!(command, Some(SKETCH_CHAMFERS[0]));
        }
    }

    /// A hovered command-search result for a chamfer mode opens the Chamfer submenu on its row.
    #[test]
    fn sketch_chamfer_search_preview_reveals_each_mode() {
        for grid in [false, true] {
            for id in SKETCH_CHAMFERS {
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                h.app.preferences.ribbon_icon_grid = grid;
                h.app.preferences.ribbon_reveal = true;
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.frames(4);
                h.app.sbox.reveal = Some(crate::shortcut_box::Reveal { id, since: h.ctx.input(|i| i.time), preview: true, back: "SKETCH".into() });
                h.frames(4);
                assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_some(), "the preview shows {id} in its submenu");
            }
        }
    }

    #[test]
    fn sketch_create_families_have_icons_and_open_their_variants() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
        h.frames(4);
        let family = crate::scenario::rect_of("menu:Line").expect("Line is a shared menu row");
        assert!(family.contains(crate::scenario::handle_at("create_family:Line").unwrap()));
        h.step(&json!({"click":{"handle":"create_family:Line"}})).unwrap();
        h.frames(4);
        for id in ["sketch.line", "sketch.line.midpoint"] {
            assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_some(), "missing variant {id}");
        }
        h.step(&json!({"click":{"handle":"dropdown:sketch.line.midpoint"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.line.midpoint"));
    }

    #[test]
    fn sketch_create_offers_interactive_splines_and_keeps_data_commands_for_scripts() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
        h.frames(4);
        for (id, input) in [
            ("sketch.spline.fit_tolerance", json!({"points":[[0,0],[5,2],[10,0]],"tolerance":0.01})),
            ("sketch.spline.control_knots", json!({"points":[[0,10],[5,12],[10,10]],"degree":2,"knots":[0,0,0,1,1,1]})),
        ] {
            assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_none(), "the menu cannot supply arguments for {id}");
            assert!(!crate::shortcut_box::search(&h.app, id).iter().any(|row| row.0 == id), "search cannot start {id} either");
            let result = h.app.run(id, input).unwrap();
            assert_eq!(result["curves"].as_array().map(Vec::len), Some(1), "{id} still runs with explicit data");
        }
        h.step(&json!({"click":{"handle":"create_family:Spline"}})).unwrap();
        h.frames(4);
        for id in ["sketch.spline.fit_point", "sketch.spline.control_point"] {
            assert!(crate::scenario::handle_at(&format!("dropdown:{id}")).is_some(), "missing interactive tool {id}");
        }
        h.step(&json!({"click":{"handle":"dropdown:sketch.spline.fit_point"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.spline.fit_point"));
    }

    /// Plain rows (Point) and family rows (Slot) span the same width, so a plain row's hover
    /// background and pin reach the drop-down's right edge.
    #[test]
    fn sketch_create_plain_and_family_rows_share_both_edges() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
        h.frames(4);
        let primary = crate::scenario::rect_of("menu:sketch.point").expect("Point is a plain row");
        let more = crate::scenario::rect_of("dropdown_more:sketch.point").expect("Point reserves its shared secondary action");
        let point = primary.union(more);
        let slot = crate::scenario::rect_of("menu:Slot").expect("Slot is a family row");
        assert!((point.left() - slot.left()).abs() < 0.5, "left edges differ: Point {point:?}, Slot {slot:?}");
        assert!((point.right() - slot.right()).abs() < 0.5, "right edges differ: Point {point:?}, Slot {slot:?}");
    }

    #[test]
    fn sketch_create_family_rows_paint_the_first_variants_icons() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let cmds: Vec<_> = solidcraft_engine_app::command_specs().into_iter().filter(|c| c.tab == "SKETCH" && c.panel == "CREATE").collect();
        crate::icon_svg::audit::start();
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            sketch_create_menu(&mut h.app, ui, &cmds, 200.0, &mut None, &mut None);
        });
        output.textures_delta.clear();
        let requested = crate::icon_svg::audit::take();
        crate::icon_svg::audit::stop();
        for family in crate::sketch_families::FAMILIES {
            let first = solidcraft_engine_app::find_command(family.commands[0]).unwrap();
            assert!(!first.icon.is_empty());
            assert!(requested.iter().any(|icon| icon.name == first.icon && !icon.placeholder), "{} must paint {}", family.label, first.icon);
        }
    }

    /// A drop-down taller than the window stops at its bottom and scrolls: the last row is
    /// reached with the arrow keys and comes into view.
    #[test]
    fn a_tall_drop_down_scrolls_inside_a_short_window() {
        for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.set", json!({"layout":mode}));
            h.call("ui.resize", json!({"width":1200,"height":320}));
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.frames(4);
            // A window this short folds the ribbon to its tabs: the tab opens its panels.
            assert!(tabs_only(&h.app));
            h.step(&json!({"click":{"handle":"tab:SKETCH"}})).unwrap();
            h.frames(4);
            h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
            h.frames(4);
            let menu = crate::scenario::rect_of("toolbar_dropdown").expect("the drop-down is open");
            assert!(menu.bottom() <= 320.0, "the drop-down runs past the window: {menu:?}");
            assert!(crate::scenario::handle_at("dropdown:sketch.text").is_some_and(|p| !menu.contains(p)), "Text starts below the fold");
            // Up from no focus goes to the last enabled row; it scrolls into view.
            h.step(&json!({"key":"ArrowUp"})).unwrap();
            h.frames(10);
            let hot = crate::scenario::handles("dropdown_hot:");
            let [(_, at)] = hot.as_slice() else { panic!("one highlighted row: {hot:?}") };
            let menu = crate::scenario::rect_of("toolbar_dropdown").unwrap();
            assert!(menu.contains(*at), "the focused last row is out of view: {at:?} in {menu:?}");
        }
    }

    /// Every row of a drop-down is shown when the window has room, even after a shorter list was
    /// shown first: another tab's panel of the same name, or the same panel collapsed (#874).
    #[test]
    fn a_drop_down_shows_all_its_rows_after_a_shorter_one() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        let open = |h: &mut crate::scenario::Harness, tab: &str, panel: &str| {
            h.app.ui.tab = tab.into();
            h.frames(4);
            h.step(&json!({"click":{"handle":format!("panel:{tab}:{panel}")}})).unwrap();
            h.frames(6);
            let menu = crate::scenario::rect_of("toolbar_dropdown").expect("the drop-down is open");
            let rows = crate::scenario::handles("dropdown:");
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(4);
            (menu, rows)
        };
        let (short, short_rows) = open(&mut h, "MANAGE", "RULES");
        let (menu, rows) = open(&mut h, "MODEL", "MODIFY");
        assert!(rows.len() > short_rows.len(), "MODEL MODIFY lists more than MANAGE RULES: {rows:?} vs {short_rows:?}");
        assert!(menu.height() > short.height(), "the longer list is taller: {menu:?} vs {short:?}");
        for (id, at) in &rows {
            assert!(menu.contains(*at), "{id} at {at:?} is cut off by the drop-down {menu:?}");
        }
    }

    /// Both layouts group Construct under Planes, Axes and Points by default, and keep the
    /// original ungrouped order when `construct_menu_groups` is turned off.
    #[test]
    fn construct_dropdown_groups_are_visible_in_list_and_grid() {
        for (grid, grouped) in [(false, true), (true, true), (false, false), (true, false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.ribbon_icon_grid = grid;
            if !grouped {
                h.app.preferences.construct_menu_groups = false;
            } else {
                assert!(h.app.preferences.construct_menu_groups);
            }
            h.call("ui.resize", json!({"width":1600,"height":1200}));
            h.app.ui.tab = "MODEL".into();
            h.frames(4);
            h.step(&json!({"click":{"handle":"panel:MODEL:CONSTRUCT"}})).unwrap();
            h.frames(6);
            let popup = h.ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_panel_open"))).unwrap();
            h.ctx = egui::Context::default();
            crate::fonts::setup_bundled_fonts(&h.ctx);
            h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_panel_open"), popup));
            let mut textures = std::collections::HashMap::new();
            let mut output = None;
            for frame in 0..12 {
                let mut drawn = h.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600., 1200.))),
                        time: Some(frame as f64 / 60.),
                        ..Default::default()
                    },
                    |ui| h.app.ui(ui),
                );
                crate::ui_kit::test_textures_update(&mut textures, &drawn.textures_delta);
                drawn.textures_delta.clear();
                output = Some(drawn);
            }
            let output = output.unwrap();
            if let Ok(dir) = std::env::var("SOLIDCRAFT_CONSTRUCT_EVIDENCE") {
                let bounds = crate::scenario::rect_of("toolbar_dropdown").unwrap().expand(8.);
                let image = crate::ui_kit::test_raster(&h.ctx, output.shapes.clone(), output.pixels_per_point, bounds, &textures);
                std::fs::create_dir_all(&dir).unwrap();
                image
                    .save(std::path::Path::new(&dir).join(format!(
                        "construct-{}-{}.png",
                        if grid { "grid" } else { "list" },
                        if grouped { "grouped" } else { "default" }
                    )))
                    .unwrap();
            }
            for heading in ["Planes", "Axes", "Points"] {
                assert_eq!(
                    crate::ui_kit::test_support::text_shapes(&output).any(|text| text.galley.text() == heading.to_uppercase()),
                    grouped,
                    "{heading} in grid={grid}, grouped={grouped}"
                );
            }
            let (cmds, _) = crate::workspace::layout("MODEL", "CONSTRUCT", &solidcraft_engine_app::command_specs()).unwrap();
            let prefix = "dropdown:";
            if !grouped {
                let mut positions: Vec<_> = cmds.iter().map(|c| (c.id, crate::scenario::handle_at(&format!("{prefix}{}", c.id)).unwrap())).collect();
                positions.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.1.x.total_cmp(&b.1.x)));
                assert_eq!(
                    positions.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                    cmds.iter().map(|c| c.id).collect::<Vec<_>>(),
                    "original order in grid={grid}"
                );
            }
            for c in &cmds {
                assert!(crate::scenario::handle_at(&format!("{prefix}{}", c.id)).is_some(), "{} remains reachable in grid={grid}", c.id);
            }
            h.step(&json!({"click":{"handle":format!("{prefix}construct.plane.offset")}})).unwrap();
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::OffsetPlane { .. })));
        }
    }

    /// A command in no group (Model › Modify's Delete) stands apart after the groups, without a
    /// heading: leaving out a pinned group (Specialise's Convert to Sheet Metal) must not move it
    /// under the group before (Bodies) (#4739).
    #[test]
    fn a_command_in_no_group_stays_apart_when_a_group_is_left_out() {
        let h = crate::scenario::Harness::new();
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = crate::workspace::layout("MODEL", "MODIFY", &specs).unwrap();
        for commands in [commands.clone(), skip_on_ribbon(commands, &["sheet.convert"])] {
            let items = command_menu_items(&h.app, "MODEL", "MODIFY", &commands);
            let delete = items.iter().position(|item| item.id == "timeline.delete").unwrap();
            assert!(delete > 0);
            assert_eq!(items[delete - 1].id, "-", "ungrouped Delete has a separator before it");
        }
    }

    /// Shared menu headings retain localized names rather than all caps.
    #[test]
    fn group_headings_keep_their_localized_names() {
        assert_eq!(group_heading_text("Edges"), "Edges", "written as named, not in capitals");
    }

    /// With `ribbon_icon_grid` on, a panel's drop-down shows the same commands as its list as
    /// large icons, at most three rows high; arrow keys move across and down; a click starts the
    /// command and closes the drop-down (#4739, #25167).
    #[test]
    fn the_icon_grid_shows_the_lists_commands_and_acts_like_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        let open = |h: &mut crate::scenario::Harness| {
            h.frames(4);
            h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
            h.frames(6);
            let menu = crate::scenario::rect_of("toolbar_dropdown").expect("the drop-down is open");
            (menu, crate::scenario::handles("dropdown:"))
        };
        let (_, list) = open(&mut h);
        let ys = list.iter().map(|(_, at)| at.y.round() as i32).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ys.len(), list.len(), "the list keeps one command per row");
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(!h.app.preferences.ribbon_icon_grid, "the list stays the default");
        h.call("ui.prefs", json!({"ribbon_icon_grid": true}));
        assert!(h.app.preferences.ribbon_icon_grid);
        let (menu, grid) = open(&mut h);
        let ids = |rows: &[(String, egui::Pos2)]| {
            let mut ids = rows.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
            ids.sort();
            ids
        };
        assert_eq!(ids(&grid), ids(&list), "the grid shows the list's commands");
        assert!(grid.len() > ui_kit::Menu::GRID_COLUMNS * ui_kit::Menu::GRID_ROWS, "MODEL CREATE is a big menu: {grid:?}");
        for (id, at) in &grid {
            assert!(menu.contains(*at), "{id} at {at:?} is outside the drop-down {menu:?}");
        }
        let ys: std::collections::BTreeSet<i32> = grid.iter().map(|(_, at)| at.y.round() as i32).collect();
        assert!(ys.len() <= ui_kit::Menu::GRID_ROWS, "at most {} rows, growing to the right: {ys:?}", ui_kit::Menu::GRID_ROWS);

        let hot = |h: &mut crate::scenario::Harness, key: &str| {
            h.step(&json!({"key": key})).unwrap();
            h.frames(3);
            let hot = crate::scenario::handles("dropdown_hot:");
            let [(_, at)] = hot.as_slice() else { panic!("one highlighted icon after {key}: {hot:?}") };
            *at
        };
        let first = hot(&mut h, "ArrowRight");
        let second = hot(&mut h, "ArrowRight");
        assert!(second.x > first.x && (second.y - first.y).abs() < 1.0, "Right moves along the row: {first:?} → {second:?}");
        let below = hot(&mut h, "ArrowDown");
        assert!(below.y > second.y, "Down moves to the row below: {second:?} → {below:?}");

        h.step(&json!({"click":{"handle":"dropdown:solid.box"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("toolbar_dropdown").is_none(), "a click closes the drop-down");
        assert!(h.app.dialog.is_some() || h.app.tool.is_some(), "and starts the command");
    }

    /// A large icon's tooltip says what the command does under its name, as its row in the list does: with a
    /// shortcut, without one, and in another language (#33801).
    #[test]
    fn a_grid_icons_tooltip_shows_the_commands_help() {
        fn contains_text(shape: &egui::Shape, expected: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text().contains(expected),
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, expected)),
                _ => false,
            }
        }
        for (language, grid) in [("en", false), ("en", true), ("de", true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.call("ui.prefs", json!({"language": language, "ribbon_icon_grid": grid}));
            h.frames(4);
            h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
            h.frames(6);
            for id in ["solid.extrude", "solid.dome"] {
                let at = crate::scenario::handle_at(&format!("dropdown:{id}")).expect(id);
                h.step(&json!({"move":[at.x, at.y]})).unwrap();
                h.frames(60);
                let help = h.app.tr_by_id(&format!("help.{id}")).to_owned();
                assert!(h.shapes.iter().any(|shape| contains_text(&shape.shape, &help)), "{language}, large icons {grid}: {id} shows {help:?}");
            }
        }
    }

    /// Every command of every MODEL drop-down is an icon the grid shows whole, including a menu
    /// opened near the window's right edge (Construct), whose groups stack or move left to fit.
    #[test]
    fn every_icon_of_a_grid_drop_down_is_shown() {
        for width in [1600, 1000] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.app.preferences.ribbon_icon_grid = true;
            h.frames(4);
            let specs = solidcraft_engine_app::command_specs();
            for panel in ["CREATE", "MODIFY", "CONSTRUCT"] {
                let Some(handle) = [format!("panel:MODEL:{panel}"), format!("collapsed:MODEL:{panel}")]
                    .into_iter()
                    .find(|handle| crate::scenario::handle_at(handle).is_some())
                else {
                    continue;
                };
                h.step(&json!({"click":{"handle":handle}})).unwrap();
                h.frames(6);
                let (commands, _) = crate::workspace::layout("MODEL", panel, &specs).unwrap();
                let shown = crate::scenario::handles("dropdown:");
                let menu = crate::scenario::rect_of("toolbar_dropdown").expect("the drop-down is open");
                assert_eq!(shown.len(), commands.len(), "{width}: MODEL {panel}: every command is an icon: {shown:?}");
                for (id, at) in &shown {
                    assert!(menu.contains(*at), "{width}: {id} at {at:?} is inside the drop-down {menu:?}");
                }
                h.step(&json!({"key":"Escape"})).unwrap();
                h.frames(3);
            }
        }
    }

    /// A quick click on a grid icon's corner, where its pin appears after a rest, starts the
    /// command instead of pinning it; after the rest the pin pins it and the drop-down stays open.
    #[test]
    fn the_grid_pin_takes_clicks_only_after_a_rest() {
        let open = |h: &mut crate::scenario::Harness| {
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.app.preferences.ribbon_icon_grid = true;
            h.frames(4);
            h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
            h.frames(4);
        };
        let mut h = crate::scenario::Harness::new();
        open(&mut h);
        let corner = vec2(ui_kit::Menu::GRID_CELL / 2.0 - 7.0, -ui_kit::Menu::GRID_CELL / 2.0 + 7.0);
        let at = crate::scenario::handle_at("dropdown:solid.box").unwrap() + corner;
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
        h.frames(3);
        assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_none(), "not pinned");
        assert!(h.app.dialog.is_some() || h.app.tool.is_some(), "the command starts");

        let mut h = crate::scenario::Harness::new();
        open(&mut h);
        h.step(&json!({"move":{"handle":"dropdown:solid.box"}})).unwrap();
        h.frames((ui_kit::Menu::GRID_PIN_DELAY * 60.0) as usize + 5);
        h.step(&json!({"click":{"handle":"dropdown_pin:solid.box"}})).unwrap();
        h.frames(3);
        assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_some(), "pinned from its corner");
        assert!(crate::scenario::rect_of("toolbar_dropdown").is_some(), "the drop-down stays open");
        assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "pinning does not run the command");
    }

    /// Sketch › Create in the grid shows every variant of each family (Line, Rectangle, …) as an
    /// icon, where the list keeps its family submenus; a click starts the tool.
    #[test]
    fn sketch_create_in_the_grid_shows_every_variant() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.preferences.ribbon_icon_grid = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
        h.frames(4);
        let cells: Vec<String> = crate::scenario::handles("dropdown:").into_iter().map(|(id, _)| id).collect();
        for id in ["sketch.line", "sketch.rectangle.center", "sketch.circle.three_point", "sketch.arc.tangent", "sketch.polygon.edge", "sketch.point"]
        {
            assert!(cells.iter().any(|c| *c == format!("dropdown:{id}")), "{id} is an icon of the grid: {cells:?}");
        }
        h.step(&json!({"click":{"handle":"dropdown:sketch.rectangle.center"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("toolbar_dropdown").is_none(), "a click closes the drop-down");
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.rectangle.center"), "and starts the tool");
    }

    /// A right-click on a drop-down's command, in the list and in the grid, opens its menu:
    /// Pin to Toolbar, Remove from Toolbar and Pin to Shortcuts act on that command.
    #[test]
    fn a_right_click_in_the_drop_down_pins_and_unpins() {
        for grid in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.app.preferences.ribbon_icon_grid = grid;
            let pick = |h: &mut crate::scenario::Harness, item: &str| {
                h.frames(4);
                h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
                h.frames(4);
                h.step(&json!({"click":{"handle":"dropdown:solid.box"},"button":"right"})).unwrap();
                h.frames(4);
                assert!(ui_kit::Menu::any_open(&h.ctx), "the shared context menu opens");
                h.step(&json!({"widget": item})).unwrap_or_else(|e| panic!("grid {grid}: {item}: {e}"));
                h.frames(4);
            };
            pick(&mut h, "Pin to Toolbar");
            assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_some(), "grid {grid}: pinned");
            pick(&mut h, "Remove from Toolbar");
            assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_none(), "grid {grid}: unpinned");
            pick(&mut h, "Pin to Shortcuts");
            assert!(h.app.sbox.pinned.iter().any(|p| p == "solid.box"), "grid {grid}: a shortcut");
            // Both compatibility settings use the shared secondary menu to pin and unpin.
            for pinned in [true, false] {
                h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
                h.frames(4);
                h.step(&json!({"move":{"handle":"dropdown:solid.box"}})).unwrap();
                h.frames(3);
                if grid {
                    // The grid has no ⋯: its corner pin takes a click after a rest.
                    h.frames((ui_kit::Menu::GRID_PIN_DELAY * 60.0) as usize + 5);
                    h.step(&json!({"click":{"handle":"dropdown_pin:solid.box"}})).unwrap();
                } else {
                    h.step(&json!({"click":{"handle":"dropdown_more:solid.box"}})).unwrap();
                    h.frames(3);
                    let item = if pinned { "Pin to Toolbar" } else { "Remove from Toolbar" };
                    h.step(&json!({"widget": item})).unwrap_or_else(|e| panic!("{item}: {e}"));
                }
                h.frames(3);
                h.step(&json!({"key":"Escape"})).unwrap();
                assert_eq!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_some(), pinned, "grid {grid}");
            }
            assert!(h.app.session.doc.features.is_empty(), "grid {grid}: pinning does not run the command");
        }
    }

    /// A command row starts the command; its secondary menu owns pinning.
    #[test]
    fn a_click_on_a_shared_command_row_starts_the_command() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.preferences.ribbon_icon_grid = true;
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
        h.frames(4);
        let at = crate::scenario::handle_at("dropdown:solid.box").unwrap();
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
        h.frames(3);
        assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box").is_none(), "not pinned");
        assert!(h.app.dialog.is_some() || h.app.tool.is_some(), "the command starts");
    }

    /// A command pinned from the grid becomes a ribbon button; Remove from Toolbar in the
    /// button's own right-click menu takes it off again, with both options on.
    #[test]
    fn a_pinned_button_is_removed_from_its_own_menu() {
        for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            a_pinned_button_is_removed_in(mode);
        }
    }

    fn a_pinned_button_is_removed_in(mode: crate::ui_kit::LayoutMode) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.set", json!({"layout":mode}));
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.preferences.ribbon_icon_grid = true;
        h.app.preferences.ribbon_menus_skip_pinned = true;
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"dropdown:solid.loft"},"button":"right"})).unwrap();
        h.frames(3);
        h.step(&json!({"widget":"Pin to Toolbar"})).unwrap();
        h.frames(3);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(4);
        assert!(crate::scenario::handle_at("button:solid.loft").is_some(), "pinned, Loft is a ribbon button");
        h.step(&json!({"click":{"handle":"button:solid.loft"},"button":"right"})).unwrap();
        h.frames(4);
        assert!(h.app.viewport.context_menu.is_some(), "the button's menu opens");
        h.step(&json!({"widget":"Remove from Toolbar"})).unwrap();
        h.frames(4);
        assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.loft").is_none(), "removed: {:?}", h.app.toolbar_custom.panels);
        assert!(crate::scenario::handle_at("button:solid.loft").is_none(), "and gone from the ribbon");
    }

    /// Sketch › Create in the grid shows every variant of each family (Line, Rectangle, …) under
    /// the family's heading, then the other tools, as large icons; a click starts the tool.
    #[test]
    fn sketch_create_defines_every_variant_in_shared_family_submenus() {
        let h = crate::scenario::Harness::new();
        let specs = solidcraft_engine_app::command_specs();
        let (commands, _) = crate::workspace::layout("SKETCH", "CREATE", &specs).unwrap();
        let items = command_menu_items(&h.app, "SKETCH", "CREATE", &commands);
        let ids = items.iter().flat_map(|item| std::iter::once(item).chain(item.children.iter())).map(|item| item.id.as_str()).collect::<Vec<_>>();
        for id in ["sketch.line", "sketch.rectangle.center", "sketch.circle.three_point", "sketch.arc.tangent", "sketch.polygon.edge", "sketch.point"]
        {
            assert!(ids.contains(&id), "{id} remains available in its family");
        }
    }

    /// With `ribbon_menus_skip_pinned`, a drop-down leaves out the commands the ribbon shows as
    /// buttons, in the list and in the grid; a panel too narrow for its buttons lists them again.
    #[test]
    fn pinned_commands_can_be_left_out_of_the_drop_down() {
        for grid in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            h.app.preferences.ribbon_icon_grid = grid;
            let rows = |h: &mut crate::scenario::Harness, panel: &str| {
                h.frames(4);
                h.step(&json!({"click":{"handle":panel}})).unwrap();
                h.frames(4);
                let rows: Vec<String> = crate::scenario::handles("dropdown:").into_iter().map(|(id, _)| id).collect();
                h.step(&json!({"key":"Escape"})).unwrap();
                rows
            };
            let all = rows(&mut h, "panel:MODEL:CREATE");
            assert!(all.iter().any(|id| id == "dropdown:solid.extrude"), "grid {grid}: listed by default: {all:?}");
            h.call("ui.prefs", json!({"ribbon_menus_skip_pinned": true}));
            let rest = rows(&mut h, "panel:MODEL:CREATE");
            for pinned in ["solid.extrude", "solid.revolve", "solid.hole"] {
                assert!(!rest.iter().any(|id| *id == format!("dropdown:{pinned}")), "grid {grid}: {pinned} is on the ribbon: {rest:?}");
            }
            assert_eq!(rest.len() + 3, all.len(), "grid {grid}: only the ribbon's buttons are left out");
            // In a window too narrow for the Extrude button, MODEL CREATE's menu lists it again.
            let narrow = (3..=16).rev().map(|w| w as f32 * 100.0).find(|w| {
                h.call("ui.resize", json!({"width": w, "height": 1000}));
                h.frames(4);
                crate::scenario::handle_at("button:solid.extrude").is_none()
            });
            assert!(narrow.is_some(), "grid {grid}: a narrow window has no room for the Extrude button");
            let panel = ["panel:MODEL:CREATE", "collapsed:MODEL:CREATE"].into_iter().find(|p| crate::scenario::handle_at(p).is_some());
            let Some(panel) = panel else { panic!("grid {grid}: MODEL CREATE is in the » menu at {narrow:?}") };
            let folded = rows(&mut h, panel);
            assert!(folded.iter().any(|id| id == "dropdown:solid.extrude"), "grid {grid}: Extrude, off the ribbon, is listed: {folded:?}");
        }
        let box_ = solidcraft_engine_app::find_command("solid.box").unwrap();
        assert_eq!(skip_on_ribbon(vec![box_], &["solid.box"]).len(), 1, "a drop-down is never left empty");
    }

    #[test]
    fn model_create_compacts_only_when_rows_exceed_available_height() {
        let h = crate::scenario::Harness::new();
        let commands: Vec<_> = ["solid.box", "solid.sphere", "solid.pipe", "solid.sweep", "solid.extrude"]
            .iter()
            .map(|id| solidcraft_engine_app::find_command(id).unwrap())
            .collect();
        let flat = command_menu_items(&h.app, "MODEL", "CREATE", &commands);
        let height = ui_kit::Menu::height(&flat);
        assert!(!compact_model_create(&flat, height, &[]));
        assert!(compact_model_create(&flat, height - 1.0, &[]));
        let compact = compact_model_create_items(flat.clone(), &[]);
        assert_eq!(compact.len(), 3);
        assert_eq!(compact[0].children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.box", "solid.sphere"]);
        assert_eq!(compact[1].children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.pipe", "solid.sweep"]);
        assert_eq!(compact[2].id, "solid.extrude");
        assert_eq!(compact[0].children, flat[..2]);
        // Leaving only one member of each family must keep the original flat
        // menu reorderable, even when the available height is very small.
        let singletons: Vec<_> =
            flat.iter().filter(|item| matches!(item.id.as_str(), "solid.box" | "solid.pipe" | "solid.extrude")).cloned().collect();
        assert!(!compact_model_create(&singletons, 1.0, &[]));
        assert_eq!(compact_model_create_items(singletons.clone(), &[]), singletons);
        assert!(!compact_model_create(&[], 0.0, &[]));
        let pinned = ["solid.box"];
        let with_pin = compact_model_create_items(flat.clone(), &pinned);
        assert_eq!(with_pin[0], flat[0], "a pinned command remains a direct, draggable row");
        assert_eq!(with_pin[1], flat[1], "a singleton family stays a direct row");
        assert_eq!(with_pin[2].children, flat[2..4], "the other family retains its command actions");
        assert!(compact_model_create(&flat, 1.0, &pinned));
        assert!(!compact_model_create(&flat, 1.0, &["solid.box", "solid.pipe"]));
        assert_eq!(compact_model_create_items(flat.clone(), &["solid.box", "solid.pipe"]), flat);
        let ordered: Vec<_> = ["solid.thread", "solid.extrude", "solid.sphere", "solid.dome", "solid.wedge", "solid.box", "solid.pipe", "solid.loft"]
            .iter()
            .map(|id| solidcraft_engine_app::find_command(id).unwrap())
            .collect();
        let flat_ordered = command_menu_items(&h.app, "MODEL", "CREATE", &ordered);
        let grouped = compact_model_create_items(flat_ordered.clone(), &[]);
        assert_eq!(grouped.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["At Face", "solid.extrude", "Primitives", "Along Path"]);
        assert_eq!(grouped[0].children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.thread", "solid.dome"]);
        assert_eq!(grouped[2].children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.sphere", "solid.wedge", "solid.box"]);
        let wedge = flat_ordered.iter().find(|item| item.id == "solid.wedge").unwrap();
        let pinned_wedge = compact_model_create_items(flat_ordered.clone(), &["solid.wedge"]);
        assert!(pinned_wedge.iter().any(|item| item == wedge), "a pinned wedge remains a direct row");
        let primitives = pinned_wedge.iter().find(|item| item.id == "Primitives").unwrap();
        assert_eq!(primitives.children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.sphere", "solid.box"]);
        assert_eq!(grouped[3].children.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["solid.pipe", "solid.loft"]);
        let mut ids = std::collections::BTreeSet::new();
        for &(_, _, commands) in MODEL_CREATE_FAMILIES {
            for &id in commands {
                assert!(ids.insert(id), "duplicate grouped command {id}");
                assert!(solidcraft_engine_app::find_command(id).is_some(), "unknown grouped command {id}");
            }
        }
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0));
        assert!(model_create_menu_room(screen, Rect::from_min_max(pos2(0.0, 100.0), pos2(100.0, 120.0))) > 500.0);
    }

    #[test]
    fn model_create_family_drag_pins_without_starting_the_command() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":600}));
        h.app.preferences.ribbon_icon_grid = false;
        h.app.preferences.ribbon_menus_skip_pinned = true;
        h.frames(4);
        let to = crate::scenario::handle_at("button:solid.revolve").unwrap();
        h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"model_create_family:Primitives"}})).unwrap();
        h.frames(4);
        let from = crate::scenario::handle_at("dropdown:solid.box").unwrap();
        h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 60, "hold_end": 60}));
        h.frames(4);
        assert_eq!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "solid.box"), Some("CREATE"));
        assert!(h.app.session.doc.features.is_empty(), "dragging out of a family must not start its command");
    }

    #[test]
    fn grouped_dropdowns_match_heading_layout_and_share_the_menu_separator() {
        for theme in ["dark", "blueprint"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            // Tall enough that the whole MODIFY menu (Transform Face made it one row longer) fits without
            // scrolling, so its separator before the ungrouped commands is on screen to count.
            h.call("ui.resize", json!({"width":1280,"height":1100}));
            h.call("ui.prefs", json!({"theme": theme, "construct_menu_groups": true, "ribbon_icon_grid": false}));
            for panel in ["panel:MODEL:MODIFY", "panel:MODEL:CONSTRUCT"] {
                h.frames(4);
                h.step(&json!({"click":{"handle":panel}})).unwrap();
                h.frames(6);
                let bounds = crate::scenario::rect_of("toolbar_dropdown").expect("the drop-down is open");
                let mut output = h.ctx.run_ui(
                    egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 1100.0))), ..Default::default() },
                    |ui| h.app.ui(ui),
                );
                output.textures_delta.clear();
                let mut rules = Vec::new();
                for clipped in &output.shapes {
                    crate::ui_kit::test_support::each_shape(&clipped.shape, &mut |shape| {
                        if let egui::Shape::LineSegment { points: [a, b], stroke } = shape
                            && (a.y - b.y).abs() < 0.01
                            && (b.x - a.x).abs() >= bounds.width() * 0.7
                            && bounds.contains(*a)
                            && bounds.contains(*b)
                        {
                            rules.push(*stroke);
                        }
                    });
                }
                let panel_name = panel.rsplit(':').next().unwrap();
                let (commands, _) = crate::workspace::layout("MODEL", panel_name, &solidcraft_engine_app::command_specs()).unwrap();
                let definitions = command_menu_items(&h.app, "MODEL", panel_name, &commands);
                assert_eq!(
                    rules.len(),
                    definitions.iter().filter(|item| item.is_sep()).count(),
                    "{theme} {panel}: each definition separator is rendered once"
                );
                let expected = crate::ui_kit::Menu::separator_stroke(&Tokens::get());
                assert!(rules.iter().all(|stroke| *stroke == expected), "{theme} {panel}: expected shared menu separator stroke");
                assert!(
                    solidcraft_theme::contrast_ratio(expected.color, Tokens::get().dialog_body) >= crate::ui_kit::Menu::SEPARATOR_MIN_CONTRAST,
                    "{theme} {panel}: separator {:?} blends into {:?}",
                    expected,
                    Tokens::get().dialog_body
                );
                h.step(&json!({"key":"Escape"})).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod panel_drop_tests {
    use super::*;

    #[test]
    fn panel_label_gap_and_margins_append_while_buttons_insert_before() {
        for target in ["label", "gap", "left margin", "right margin", "button"] {
            let mut h = crate::scenario::Harness::new();
            h.step(&json!({"click":{"handle":"panel:MODEL:CREATE"}})).unwrap();
            let label = crate::scenario::handle_at("panel:MODEL:CREATE").unwrap();
            let panel = crate::scenario::rect_of("panel:MODEL:CREATE").unwrap();
            let destination = match target {
                "gap" => label - vec2(0.0, 10.0),
                "left margin" => pos2(panel.left() + 1.0, label.y - 30.0),
                "right margin" => pos2(panel.right() - 1.0, label.y - 30.0),
                "button" => crate::scenario::handle_at("button:solid.extrude").unwrap(),
                _ => label,
            };
            h.step(&json!({"drag":[{"handle":"dropdown:solid.cylinder"}, [destination.x,destination.y]],"steps":12})).unwrap();
            h.step(&json!({"key":"Escape"})).unwrap();
            let order = if target == "button" {
                json!(["button:solid.cylinder", "button:solid.extrude", "button:solid.revolve", "button:solid.hole"])
            } else {
                json!(["button:solid.extrude", "button:solid.revolve", "button:solid.hole", "button:solid.cylinder"])
            };
            h.step(&json!({"expect":{"handle_order":order,"tool":null,"dialog":null,"errors":0}})).unwrap();
            assert!(h.app.session.doc.features.is_empty(), "{target}: pinning must not run the command");
            h.step(&json!({"restart":"close"})).unwrap();
            h.step(&json!({"expect":{"handle_order":order}})).unwrap();
        }
    }

    #[test]
    fn panel_label_drop_moves_a_button_between_panels() {
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({"drag":[{"handle":"button:solid.extrude"},{"handle":"panel:MODEL:MODIFY"}],"steps":12})).unwrap();
        h.step(&json!({"expect":{"handle_order":["button:solid.fillet","button:solid.chamfer","button:solid.shell","button:solid.extrude"],"tool":null,"dialog":null,"errors":0}})).unwrap();
        h.step(&json!({"restart":"close"})).unwrap();
        h.step(&json!({"expect":{"handle_order":["button:solid.shell","button:solid.extrude"]}})).unwrap();
    }
}

#[cfg(test)]
mod dropdown_toggle_tests {
    use crate::scenario::{Harness, rect_of};
    use serde_json::json;

    /// A second click on the button that opened a drop-down closes it (#1522): the workspace
    /// switcher's menu, and a panel's command list.
    #[test]
    fn a_second_click_on_its_button_closes_a_drop_down() {
        let mut h = Harness::new();
        h.frames(3);
        let ws = rect_of("workspace_switcher").unwrap().center();
        h.step(&json!({"click": [ws.x, ws.y]})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "the first click opens the workspace menu");
        h.step(&json!({"click": [ws.x, ws.y]})).unwrap();
        h.frames(2);
        assert!(h.app.viewport.context_menu.is_none(), "the second click closes it instead of reopening it");
        h.step(&json!({"click": [ws.x, ws.y]})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "and a third opens it again");
        h.step(&json!({"key": "Escape"})).unwrap();

        h.step(&json!({"click": {"handle": "panel:MODEL:CREATE"}})).unwrap();
        h.frames(2);
        assert!(rect_of("toolbar_dropdown").is_some(), "the first click opens the panel's list");
        h.step(&json!({"click": {"handle": "panel:MODEL:CREATE"}})).unwrap();
        h.frames(2);
        assert!(rect_of("toolbar_dropdown").is_none(), "the second click closes it");
    }

    #[test]
    fn ribbon_panel_menus_follow_hover_only_after_click_and_only_when_enabled() {
        for follow_hover in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":1600,"height":1000}));
            let prefs = h.call("ui.prefs", json!({"ribbon_menus_follow_hover":follow_hover}));
            assert_eq!(prefs["result"]["ribbon_menus_follow_hover"], follow_hover);
            let create = "panel:MODEL:CREATE";
            let modify = "panel:MODEL:MODIFY";
            let move_to = |h: &mut Harness, handle| {
                h.step(&json!({"move":{"handle":handle}})).unwrap();
                h.frames(3);
            };
            move_to(&mut h, create);
            assert!(rect_of("toolbar_dropdown").is_none(), "hover alone never opens a menu");
            h.step(&json!({"click":{"handle":create}})).unwrap();
            h.frames(3);
            let create_menu = rect_of("toolbar_dropdown").expect("Create menu");
            move_to(&mut h, "dropdown:solid.box");
            assert_eq!(rect_of("toolbar_dropdown"), Some(create_menu), "moving into the menu keeps it open");

            move_to(&mut h, modify);
            if follow_hover {
                let modify_menu = rect_of("toolbar_dropdown").expect("Modify menu");
                assert!(modify_menu.left() > create_menu.left(), "hover switches to the panel on the right");
                move_to(&mut h, create);
                assert_eq!(rect_of("toolbar_dropdown"), Some(create_menu), "hover also switches to the left");
            } else {
                assert_eq!(rect_of("toolbar_dropdown"), Some(create_menu), "click-only mode ignores sibling hover");
            }
            let outside = h.app.viewport.rect.unwrap().right_bottom() - egui::vec2(40.0, 60.0);
            h.step(&json!({"move":[outside.x,outside.y]})).unwrap();
            h.frames(3);
            assert_eq!(rect_of("toolbar_dropdown"), (!follow_hover).then_some(create_menu), "only hover mode closes on leaving");
            if follow_hover {
                move_to(&mut h, modify);
                assert!(rect_of("toolbar_dropdown").is_none(), "returning to the ribbon still needs a click");
            }
        }
    }

    #[test]
    fn hover_follow_keeps_the_panel_open_inside_a_shared_flyout() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.ribbon_menus_follow_hover = true;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"panel:SKETCH:CREATE"}})).unwrap();
        h.frames(3);
        let root = rect_of("toolbar_dropdown").unwrap();
        h.step(&json!({"move":{"handle":"create_family:Rectangle"}})).unwrap();
        h.frames(30);
        let child = crate::scenario::handle_at("dropdown:sketch.rectangle.center").unwrap();
        assert!(!root.contains(child), "the regression must exercise a row outside the root popup");
        h.step(&json!({"move":[child.x,child.y]})).unwrap();
        h.frames(4);
        assert!(rect_of("toolbar_dropdown").is_some(), "a child flyout belongs to the open panel");
        h.step(&json!({"click":{"handle":"dropdown:sketch.rectangle.center"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("sketch.rectangle.center"));
    }

    /// A click on the lit button of the sketch tool in use ends it, so clicks in the view select
    /// again and Ctrl+click adds lines to the selection (#10151); a constraint in the ribbon's
    /// grid ends the same way. With the preference off, the click starts the tool again.
    #[test]
    fn a_second_click_on_a_running_tools_button_ends_it() {
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.set_origin_shown(false);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-20,-20],"p1":[20,20]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-10,-10],"p1":[10,10]})).unwrap();
        h.app.cam.distance = 100.0;
        h.settle();
        let grid = format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[0]);
        for handle in ["button:sketch.line", "button:sketch.dimension", grid.as_str()] {
            h.step(&json!({"click": {"handle": handle}})).unwrap();
            let running = h.app.tool.as_ref().map(|t| t.cmd);
            assert!(running.is_some(), "{handle}: the first click starts the tool");
            h.frames(30);
            h.step(&json!({"click": {"handle": handle}})).unwrap();
            assert!(h.app.tool.is_none(), "{handle}: the second click ends {running:?}");
            h.frames(30);
        }
        // With no tool running, clicks select, and Ctrl+click adds lines of both rectangles.
        for (i, p) in [[-15.0, 20.0], [20.0, 15.0], [-5.0, 10.0], [10.0, 5.0]].iter().enumerate() {
            let at = h.call("ui.at", json!({"sketch": p}))["result"].clone();
            h.step(&json!({"click": at, "ctrl": i > 0})).unwrap();
        }
        let curves = h.app.session.selection.iter().filter(|s| matches!(s, Sel::SketchCurve { .. })).count();
        assert_eq!(curves, 4, "{:?}", h.app.session.selection);
        // The old way, behind the preference: the click starts the tool again.
        h.app.preferences.ribbon_click_ends_tool = false;
        h.step(&json!({"click": {"handle": "button:sketch.line"}})).unwrap();
        h.frames(30);
        h.step(&json!({"click": {"handle": "button:sketch.line"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.line"));
        // A second click on a dialog command's button (Extrude) also closes it when enabled.
        h.app.preferences.ribbon_click_ends_tool = true;
        h.app.finish_sketch();
        h.settle();
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
        h.frames(30);
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        assert!(h.app.dialog.is_none(), "second click closes the extrude dialog");
        h.app.preferences.ribbon_click_ends_tool = false;
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
        h.frames(30);
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
    }

    /// Every window open lights the button of the command that opened it, not only the tool or
    /// command dialog: Parameters open beside Extrude lights both. A second click on a lit
    /// window's button closes it as its close button does; with the preference off, it opens
    /// the command again.
    #[test]
    fn every_open_window_shows_its_button_pressed_and_a_second_click_closes_it() {
        use super::{end_running_tool, shows_pressed};
        use crate::SolveApp;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"w","expression":"10 mm"})).unwrap();
        h.app.run("solid.box", json!({"length":"w","width":10,"height":10})).unwrap();
        h.app.ui.tab = "SOLID".into();
        h.settle();
        let lit = |h: &Harness| ["parameters.change", "solid.extrude"].map(|id| shows_pressed(&h.app, id));
        assert_eq!(lit(&h), [false, false]);
        h.step(&json!({"click": {"handle": "button:parameters.change"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.is_some(), "the first click opens Parameters");
        assert_eq!(lit(&h), [true, false], "Parameters' button lights while its window is open");
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
        assert_eq!(lit(&h), [true, true], "Parameters beside Extrude: both buttons lit");
        h.step(&json!({"click": {"handle": "button:parameters.change"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.is_none(), "the second click closes Parameters");
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"), "and leaves Extrude open");
        assert_eq!(lit(&h), [false, true]);
        h.step(&json!({"click": {"handle": "button:solid.extrude"}})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none());
        // The old way, behind the preference: the click opens the window afresh.
        h.app.preferences.ribbon_click_ends_tool = false;
        for _ in 0..2 {
            h.step(&json!({"click": {"handle": "button:parameters.change"}})).unwrap();
            h.frames(3);
            assert!(h.app.params.is_some(), "with the preference off, a click on the lit button keeps Parameters open");
        }
        h.app.preferences.ribbon_click_ends_tool = true;
        // The other windows with a place of their own light and close the same way.
        let open: [(&str, fn(&SolveApp) -> bool); 4] = [
            ("document.metadata", |app| app.design_properties.is_some()),
            ("document.inspect", |app| app.design_report.is_some()),
            ("view.parts_library", |app| app.preferences.library_open),
            ("sketch.inspect", |app| app.sketch_report.is_some()),
        ];
        for (id, is_open) in open {
            if id == "sketch.inspect" {
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.settle();
            }
            h.app.start(id);
            h.frames(3);
            assert!(is_open(&h.app) && shows_pressed(&h.app, id), "{id}: open and lit");
            assert!(end_running_tool(&mut h.app, id), "{id}: the second click closes it");
            h.frames(3);
            assert!(!is_open(&h.app) && !shows_pressed(&h.app, id), "{id}: closed and no longer lit");
        }
    }

    /// A tool pinned into the Finish Sketch group, the one at the ribbon's right edge, shows
    /// pressed while it runs like any other tool button; only Finish and Cancel never do, not
    /// even under a press.
    #[test]
    fn a_tool_pinned_into_the_finish_group_shows_pressed_while_it_runs() {
        fn flat(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| flat(s, out)),
                s => out.push(s.clone()),
            }
        }
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        crate::toolbar_custom::reorder(&mut h.app, "SKETCH", "sketch.ellipse", "FINISH SKETCH", None);
        h.settle();
        h.step(&json!({"click": {"handle": "button:sketch.ellipse"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.ellipse"), "the click starts the tool");
        h.frames(3);
        let soft = crate::workspace::tab_accent(&solidcraft_theme::Tokens::get(), "SKETCH").soft;
        let pressed = |h: &Harness, id: &str| {
            let r = rect_of(&format!("button:{id}")).unwrap();
            let mut all = Vec::new();
            h.shapes.iter().for_each(|s| flat(&s.shape, &mut all));
            all.iter().any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == soft))
        };
        assert!(pressed(&h, "sketch.ellipse"), "the running tool's button is pressed");
        // A press lights any other button while the pointer is down; Finish, Cancel and Finish
        // with AutoConstrain (a button only once pinned) stay plain. None runs as a tool or
        // leaves a dialog, so a press is how they would light.
        for exit in ["sketch.finish", "sketch.cancel", "sketch.finish_auto_constrain"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            crate::toolbar_custom::pin(&mut h.app, "SKETCH", exit).unwrap();
            h.settle();
            let at = crate::scenario::handle_at(&format!("button:{exit}")).unwrap();
            h.frame_with(crate::test_support::pointer(at, true));
            assert!(!pressed(&h, exit), "a press on {exit} does not show it pressed");
        }
    }

    /// Ribbon Tabs Only folds the ribbon to its tab row (#10112) in both layouts: a tab's click
    /// opens its panels over the view, a command starting or the pointer leaving closes them, and
    /// the command again keeps the whole ribbon shown.
    #[test]
    fn ribbon_tabs_only_folds_to_the_tab_row_and_a_tab_opens_over_the_view() {
        for layout in ["compact", "floating"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("view.layout", json!({ "mode": layout })).unwrap();
            h.frames(3);
            assert!(!h.app.preferences.ribbon_tabs_only, "off by default");
            let whole = rect_of("toolbar").unwrap();
            let whole_view = h.app.viewport.rect.unwrap();
            assert!(rect_of("ribbon:folded").is_none());

            h.app.start("view.ribbon_tabs_only");
            h.frames(3);
            assert!(h.app.preferences.ribbon_tabs_only, "{layout}: the command folds the ribbon");
            let folded = rect_of("ribbon:folded").unwrap();
            assert!(folded.height() <= super::TAB_ROW_HEIGHT + 1.0, "{layout}: only the tab row is left: {folded:?}");
            assert!(rect_of("panel:MODEL:CREATE").is_none(), "{layout}: no panels while folded");
            assert_eq!(h.app.viewport.rect.unwrap(), whole_view, "{layout}: folding preserves the canvas domain");

            // A tab's click opens its panels over the view, as tall as the whole ribbon.
            let tab = rect_of("toolbar_tab:SURFACE").unwrap().center();
            h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
            h.frames(2);
            assert_eq!(h.app.ui.tab, "SURFACE");
            assert!(h.app.ui.ribbon_open, "{layout}: the tab's panels open");
            let open = rect_of("ribbon:open").unwrap();
            assert!((open.height() - whole.height()).abs() <= 2.0 * crate::ui_kit::SHELL_GAP + 1.0, "{layout}: {open:?} vs {whole:?}");
            assert!(rect_of("panel:SURFACE:CREATE").is_some(), "{layout}: the panels are drawn");
            assert_eq!(h.app.viewport.rect.unwrap(), whole_view, "{layout}: the open ribbon overlays the canvas");

            // The pointer leaving the panels closes them.
            let away = h.app.viewport.rect.unwrap().center() + egui::vec2(0.0, 150.0);
            h.step(&json!({"move": [away.x, away.y]})).unwrap();
            h.frames(2);
            assert!(!h.app.ui.ribbon_open, "{layout}: leaving closes the panels");
            assert!(rect_of("ribbon:open").is_none());

            // A command started from them closes them too.
            h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
            h.frames(2);
            assert!(h.app.ui.ribbon_open);
            h.app.start("view.grid");
            h.frames(2);
            assert!(!h.app.ui.ribbon_open, "{layout}: a command closes the panels");

            // The command again keeps the whole ribbon shown.
            h.app.ui.tab = "SURFACE".into();
            h.app.start("view.ribbon_tabs_only");
            h.frames(3);
            assert!(!h.app.preferences.ribbon_tabs_only);
            assert_eq!(h.app.ui.tab, "SURFACE", "{layout}: the ribbon keeps its tab");
            assert!(rect_of("ribbon:folded").is_none());
            assert_eq!(rect_of("toolbar").unwrap().height(), whole.height(), "{layout}");
            assert!(h.app.run("view.ribbon_tabs_only", json!({"on": true})).is_ok());
            assert!(h.app.preferences.ribbon_tabs_only, "{layout}: `on` sets it");
            assert!(h.app.session.undo.is_empty(), "{layout}: a window setting, not a design change");
        }
    }

    /// #39090: a finger's tap on a folded ribbon's tab opens its panels, and they stay open once the
    /// finger is lifted, until a tap elsewhere. A mouse that leaves the window still closes them.
    #[test]
    fn ribbon_tabs_only_stays_open_after_a_tap_until_a_tap_elsewhere() {
        fn finger(at: egui::Pos2, down: bool) -> Vec<egui::Event> {
            let phase = if down { egui::TouchPhase::Start } else { egui::TouchPhase::End };
            let mut events = vec![egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: at, force: None }];
            events.extend(crate::test_support::pointer(at, down));
            if !down {
                events.push(egui::Event::PointerGone);
            }
            events
        }
        for layout in ["compact", "floating"] {
            // The press and the lift in a frame each, or a tap so quick that one frame has both.
            for quick in [false, true] {
                let mut h = Harness::new();
                h.app.home.open = false;
                h.app.run("view.layout", json!({ "mode": layout })).unwrap();
                h.app.start("view.ribbon_tabs_only");
                h.frames(3);
                let tap = |h: &mut Harness, at: egui::Pos2| {
                    if quick {
                        h.frame_with([finger(at, true), finger(at, false)].concat());
                    } else {
                        h.frame_with(finger(at, true));
                        h.frame_with(finger(at, false));
                    }
                    h.frames(3);
                };
                let tab = rect_of("toolbar_tab:SURFACE").unwrap().center();
                tap(&mut h, tab);
                assert_eq!(h.app.ui.tab, "SURFACE");
                assert!(h.app.ui.ribbon_open, "{layout}, quick: {quick}: the panels stay open once the finger is lifted");
                assert!(rect_of("panel:SURFACE:CREATE").is_some(), "{layout}, quick: {quick}: the panels are drawn");

                let away = h.app.viewport.rect.unwrap().center() + egui::vec2(0.0, 150.0);
                tap(&mut h, away);
                assert!(!h.app.ui.ribbon_open, "{layout}, quick: {quick}: a tap elsewhere closes the panels");

                h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
                h.frames(2);
                assert!(h.app.ui.ribbon_open, "{layout}, quick: {quick}: a mouse opens them after a finger");
                h.frame_with(vec![egui::Event::PointerGone]);
                h.frames(2);
                assert!(!h.app.ui.ribbon_open, "{layout}, quick: {quick}: the mouse leaving the window closes the panels");

                tap(&mut h, tab);
                assert!(h.app.ui.ribbon_open, "{layout}, quick: {quick}: a finger opens them after a mouse");
                h.frame_with(vec![egui::Event::PointerMoved(tab + egui::vec2(2.0, 0.0)), egui::Event::PointerGone]);
                h.frames(2);
                assert!(!h.app.ui.ribbon_open, "{layout}, quick: {quick}: a mouse that comes and leaves in one frame closes the panels");
            }
        }
    }

    /// Switching tabs with a panel's drop-down open forgets that drop-down, so the pointer leaving
    /// the overlay still closes it (#10112).
    #[test]
    fn ribbon_tabs_only_closes_after_a_tab_switch_with_a_panel_menu_open() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.frames(3);
        h.app.start("view.ribbon_tabs_only");
        h.frames(3);
        let tab = rect_of("toolbar_tab:MODEL").unwrap().center();
        h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "panel:MODEL:MODIFY"}})).unwrap();
        h.frames(2);
        let key = egui::Id::unique("sc_panel_open");
        assert!(h.app.ui.ribbon_open);
        assert!(h.ctx.data(|d| d.get_temp::<egui::Id>(key)).is_some(), "the panel menu is open");
        let other = rect_of("toolbar_tab:SURFACE").unwrap().center();
        h.step(&json!({"click": [other.x, other.y]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.ui.tab, "SURFACE");
        assert!(h.app.ui.ribbon_open, "the other tab's panels are shown");
        assert!(h.ctx.data(|d| d.get_temp::<egui::Id>(key)).is_none(), "the old menu is forgotten");
        let away = h.app.viewport.rect.unwrap().center() + egui::vec2(0.0, 150.0);
        h.step(&json!({"move": [away.x, away.y]})).unwrap();
        h.frames(2);
        assert!(!h.app.ui.ribbon_open, "leaving still closes the overlay");
    }

    /// #25585: in Ribbon Tabs Only mode, moving the pointer below the expanded ribbon into a
    /// split-button's variant dropdown keeps the ribbon and dropdown open so the user can choose
    /// a variant; choosing a variant, dismissing outside, or switching tabs still closes cleanly.
    #[test]
    fn ribbon_tabs_only_keeps_split_button_dropdown_open_below_ribbon() {
        for layout in ["compact", "floating"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("view.layout", json!({ "mode": layout })).unwrap();
            h.app.run("sketch.create", json!({ "plane": "XY" })).unwrap();
            h.app.start("view.ribbon_tabs_only");
            h.frames(3);
            assert!(h.app.preferences.ribbon_tabs_only);
            assert_eq!(h.app.ui.tab, "SKETCH");

            // Open the Sketch tab overlay and Rectangle's split-button dropdown.
            let tab = rect_of("toolbar_tab:SKETCH").unwrap().center();
            h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
            h.frames(2);
            assert!(h.app.ui.ribbon_open, "{layout}: Sketch panels open");
            let open_rect = rect_of("ribbon:open").unwrap();
            h.step(&json!({"click": {"handle": "family:Rectangle"}})).unwrap();
            h.frames(2);
            assert!(crate::ui_kit::Menu::any_open(&h.ctx), "{layout}: Rectangle variants dropdown opens");

            // Pick a variant row that sits below the expanded ribbon's outline.
            let row = rect_of("menu:sketch.rectangle.center")
                .or_else(|| rect_of("menu:sketch.rectangle.edge_center"))
                .expect("Rectangle variant row published");
            assert!(row.center().y > open_rect.bottom(), "{layout}: variant row {row:?} must lie below ribbon {open_rect:?}");

            // Moving the pointer onto that row must keep both the ribbon overlay and dropdown open.
            h.step(&json!({"move": [row.center().x, row.center().y]})).unwrap();
            h.frames(3);
            assert!(h.app.ui.ribbon_open, "{layout}: ribbon stays open while pointer is in split dropdown");
            assert!(crate::ui_kit::Menu::any_open(&h.ctx), "{layout}: split dropdown stays open below ribbon");

            // Clicking the variant starts it and closes both dropdown and ribbon overlay.
            h.step(&json!({"click": [row.center().x, row.center().y]})).unwrap();
            h.frames(2);
            assert!(!h.app.ui.ribbon_open, "{layout}: choosing a variant closes the ribbon overlay");
            assert!(!crate::ui_kit::Menu::any_open(&h.ctx), "{layout}: choosing a variant closes the dropdown");
            assert!(
                h.app.tool.as_ref().is_some_and(|t| matches!(t.cmd, "sketch.rectangle.center" | "sketch.rectangle.edge_center")),
                "{layout}: chosen rectangle variant started: {:?}",
                h.app.tool.as_ref().map(|t| t.cmd)
            );

            // Reopen the split dropdown and dismiss it by clicking empty canvas below the ribbon.
            h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": "family:Rectangle"}})).unwrap();
            h.frames(2);
            assert!(crate::ui_kit::Menu::any_open(&h.ctx));
            let away = h.app.viewport.rect.unwrap().center() + egui::vec2(200.0, 200.0);
            h.step(&json!({"click": [away.x, away.y]})).unwrap();
            h.frames(2);
            assert!(!crate::ui_kit::Menu::any_open(&h.ctx), "{layout}: outside click closes dropdown");
            assert!(!h.app.ui.ribbon_open, "{layout}: outside click closes ribbon overlay");

            // Reopen the split dropdown, switch to another tab, then leave the ribbon.
            h.step(&json!({"click": [tab.x, tab.y]})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": "family:Rectangle"}})).unwrap();
            h.frames(2);
            let other = rect_of("toolbar_tab:MODEL").unwrap().center();
            h.step(&json!({"click": [other.x, other.y]})).unwrap();
            h.frames(2);
            assert_eq!(h.app.ui.tab, "MODEL");
            h.step(&json!({"move": [away.x, away.y]})).unwrap();
            h.frames(3);
            assert!(!h.app.ui.ribbon_open, "{layout}: leaving after tab switch still closes overlay");
        }
    }

    /// A drop-down row's help tooltip names the key the command runs from now, not its default.
    #[test]
    fn a_drop_down_row_tooltip_names_a_rebound_key() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.frames(3);
        crate::keymap::bind(&mut h.app, "solid.shell", "Shift+J", false).unwrap();
        h.step(&json!({"click": {"handle": "panel:MODEL:MODIFY"}})).unwrap();
        h.frames(2);
        h.step(&json!({"move": {"handle": "dropdown:solid.shell"}})).unwrap();
        h.frames(40);
        let command = solidcraft_engine_app::find_command("solid.shell").unwrap();
        let tip = super::command_items(&h.app, &[command]).remove(0).tip.expect("Shell has a shared command tooltip");
        assert!(tip.contains("Shift+J"), "the command tooltip names the rebound key");
        assert!(h.widget(&tip).is_some(), "the actual shared tooltip renders the rebound key and command help");
    }
}

#[cfg(test)]
mod app_bar_tests {
    use super::*;

    /// Plugin entries still appear in the menu after their individual buttons are removed.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn plugin_ribbon_pins_hide_only_buttons_and_keep_new_commands_pinned() {
        let mut h = crate::scenario::Harness::new();
        let root = h.dir.join("plugin-ribbon-pins");
        let package = root.join("toolbox");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("entry.wasm"), []).unwrap();
        std::fs::write(
            package.join("plugin.json"),
            json!({
                "id":"toolbox", "name":"Toolbox", "version":"1.0", "capabilities":["commands@0.1"],
                "runtime":{"module":"entry.wasm","commands":[],"entries":[
                    {"name":"one","effect":"read"},
                    {"name":"two","effect":"read"}
                ]}
            })
            .to_string(),
        )
        .unwrap();
        h.app.session.plugin_state.plugins_dir = Some(root);
        crate::plugin_menu::refresh(&mut h.app);
        let first = "plugin_entry:toolbox:one";
        let second = "plugin_entry:toolbox:two";

        let examine = |h: &crate::scenario::Harness| {
            let mut result = None;
            crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
                let data = RibbonPanels::new(&h.app, ui, "MODEL", &[], ui.painter());
                let plugin = data.plugins.as_ref().expect("plugins stay accessible on the Model tab");
                result = Some((
                    plugin.buttons.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
                    plugin.all.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
                ));
            });
            result.unwrap()
        };
        let (buttons, menu) = examine(&h);
        assert_eq!(buttons, vec![first.to_string(), second.to_string()]);
        assert_eq!(menu, vec![first.to_string(), second.to_string()]);

        let pins = crate::plugin_menu::ribbon_pin_rows(&h.app);
        let root = pins.iter().find(|item| item.id == "plugin:0").unwrap();
        let pin = root.children[0].secondary.as_ref().unwrap();
        assert_eq!(pin.checked, Some(true));
        assert!(pin.keep_open);
        assert_eq!(pin.id, format!("plugin_pin:{first}"));
        dispatch_command_menu(&mut h.app, pin, None);
        let (buttons, menu) = examine(&h);
        assert_eq!(buttons, vec![second.to_string()], "only the removed command leaves the ribbon");
        assert_eq!(menu, vec![first.to_string(), second.to_string()], "it remains runnable from the group menu");

        h.app.toolbar_custom.toggle_plugin_pin(second);
        let (buttons, menu) = examine(&h);
        assert!(buttons.is_empty(), "a group with zero pinned commands has a collapsed menu");
        assert_eq!(menu, vec![first.to_string(), second.to_string()], "all entries are still available");

        let saved = h.app.toolbar_custom.prefs();
        let mut restored = crate::toolbar_custom::ToolbarCustom::default();
        restored.load(&saved);
        assert!(!restored.plugin_pinned(first) && !restored.plugin_pinned(second));
        assert!(restored.plugin_pinned("plugin_entry:toolbox:three"), "a newly installed command starts pinned");
    }

    #[test]
    fn update_chip_uses_on_accent_for_text_and_icon_in_every_state() {
        use crate::ui_kit::app_bar_layout::application::{CONTENT_PADDING, GAP};
        use crate::ui_kit::test_support::{raster, textures_update};
        for theme in ["green-phosphor", "dark", "light"] {
            let mut h = crate::scenario::Harness::new();
            h.call("ui.prefs", json!({"theme": theme}));
            h.frames(3);
            let t = Tokens::get();
            if let Some(dir) = std::env::var_os("SOLIDCRAFT_UPDATE_CHIP_EVIDENCE") {
                h.app.home.open = false;
                h.app.custom_titlebar = true;
                h.app.updater.kind = Some(crate::update::InstallKind::WindowsExe);
                h.app.updater.release = Some(
                    crate::update::Release::parse(
                        &serde_json::to_vec(&json!({
                            "tag_name": "v99.0.0", "name": "SolidCraft 99.0.0", "body": "", "assets": [],
                            "html_url": "https://github.com/tangency-labs/solidcraft/releases/tag/v99.0.0"
                        }))
                        .unwrap(),
                    )
                    .unwrap(),
                );
                let ctx = crate::fonts::test_context();
                let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0));
                let mut textures = std::collections::HashMap::new();
                for frame in 0..5 {
                    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64), ..Default::default() }, |ui| {
                        h.app.logic(ui.ctx());
                        h.app.ui(ui);
                    });
                    textures_update(&mut textures, &output.textures_delta);
                    output.textures_delta.clear();
                    if frame == 4 {
                        std::fs::create_dir_all(&dir).unwrap();
                        raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures)
                            .save(std::path::Path::new(&dir).join(format!("{theme}-window.png")))
                            .unwrap();
                    }
                }
            }
            for (state, hover, focus) in [("normal", false, false), ("hover", true, false), ("focus", false, true)] {
                for labeled in [true, false] {
                    let ctx = crate::fonts::test_context();
                    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 80.0));
                    let span = Rect::from_min_size(pos2(20.0, 20.0), vec2(270.0, 26.0));
                    let mut textures = std::collections::HashMap::new();
                    let mut chip = Rect::NOTHING;
                    for frame in 0..3 {
                        let events = if hover && frame > 0 { vec![egui::Event::PointerMoved(chip.center())] } else { vec![] };
                        let mut output = ctx.run_ui(
                            egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64), events, focused: true, ..Default::default() },
                            |ui| {
                                ui.painter().rect_filled(bounds, 0.0, t.app_bar);
                                if focus {
                                    ui.memory_mut(|m| m.request_focus(ui.scope_id().with(("sc_offer_pill", "test:update"))));
                                }
                                let (rect, response) = offer_pill(ui, span, labeled, &["Update"], 0.0, "update", "test:update", false).unwrap();
                                chip = rect;
                                if frame > 0 {
                                    assert_eq!(response.hovered(), hover);
                                    assert_eq!(response.has_focus(), focus);
                                }
                            },
                        );
                        textures_update(&mut textures, &output.textures_delta);
                        output.textures_delta.clear();
                        let image = raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                        if frame == 2 {
                            let glyph_x = if labeled { chip.left() + CONTENT_PADDING + app_bar::PILL_ICON_SIZE / 2.0 } else { chip.center().x };
                            let glyph =
                                Rect::from_center_size(pos2(glyph_x, chip.center().y), vec2(app_bar::PILL_ICON_SIZE, app_bar::PILL_ICON_SIZE));
                            if let Some(dir) = std::env::var_os("SOLIDCRAFT_UPDATE_CHIP_EVIDENCE") {
                                std::fs::create_dir_all(&dir).unwrap();
                                image.save(std::path::Path::new(&dir).join(format!("{theme}-{state}-{labeled}.png"))).unwrap();
                            }
                            for area in [Some(glyph), labeled.then(|| Rect::from_min_max(pos2(glyph.right() + GAP, chip.top()), chip.right_bottom()))]
                                .into_iter()
                                .flatten()
                            {
                                assert!(
                                    image
                                        .enumerate_pixels()
                                        .any(|(x, y, p)| area.contains(pos2(x as f32, y as f32)) && p.0[..3] == t.on_accent.to_array()[..3]),
                                    "{theme}/{state}: on_accent ink in {area:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn toolbar_focus_rings_hug_bar_bodies_and_follow_lifted_tile_cells() {
        use crate::scenario::{Harness, rect_of};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1920,"height":1000}));
        h.app.start("ui.appBarCustomize");
        h.frames(12);
        for id in ["file", "save", "report", "version", "donate", "discord"] {
            if rect_of(&format!("appbar:edit:{id}")).is_none() {
                continue;
            }
            h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("appbar_edit", id))));
            h.frames(12);
            let hit = rect_of(&format!("appbar:edit:{id}")).unwrap();
            let pill = matches!(id, "report" | "donate" | "discord");
            let body = Rect::from_center_size(hit.center(), vec2(hit.width(), if pill { app_bar::PILL_HEIGHT } else { app_bar::ITEM_HEIGHT }));
            let mut shapes = Vec::new();
            for clipped in &h.shapes {
                tray_paint_leaves(&clipped.shape, &mut shapes);
            }
            assert!(shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if (r.rect.min - body.min).length() < 0.1 && (r.rect.max - body.max).length() < 0.1 && r.corner_radius == egui::CornerRadius::same(if pill { app_bar::ITEM_PILL_RADIUS } else { app_bar::ITEM_RADIUS }) && r.stroke == Stroke::new(1.5, Tokens::get().accent))), "{id}: focus matches {body:?}; focused {:?}; rings {:?}", h.ctx.memory(|m| m.focused()), shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = s { (r.stroke.width == 1.5).then_some((r.rect, r.stroke)) } else { None }).collect::<Vec<_>>());
        }
        crate::app_bar_custom::run(&mut h.app, &json!({"item":"save","action":"hide"}));
        h.frames(2);
        let cell = rect_of("appbar:cell:save").unwrap();
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("appbar_tile", "save"))));
        h.step(&json!({"move":[cell.center().x,cell.center().y]})).unwrap();
        h.frames(12);
        assert!(h.shapes.iter().any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(r) if ((clipped.transform_after_tessellation * r.rect.min).y - cell.top() + 2.0).abs() <= 0.1 && r.rect.size() == cell.size() && r.corner_radius == egui::CornerRadius::same(9) && r.stroke == Stroke::new(1.5, Tokens::get().accent))), "tile focus follows its lifted cell after pixel snapping");
    }

    #[test]
    fn app_bar_space_tile_places_repeatable_items_and_delete_persists() {
        use crate::scenario::{Harness, handle_at};
        use ui_kit::app_bar_items::{Layout, Preset};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        for _ in 0..2 {
            h.step(&json!({"click":{"handle":"appbar:tile:space"}})).unwrap();
            h.frames(3);
        }
        let spaces: Vec<_> = h.app.toolbar_custom.app_bar.items.iter().filter(|p| p.id.starts_with("space:")).map(|p| p.id.clone()).collect();
        assert_eq!(spaces.len(), 2);
        assert_ne!(spaces[0], spaces[1]);
        assert!(crate::scenario::rect_of("appbar:badge:space").is_none());
        assert_eq!(h.app.toolbar_custom.app_bar.preset(&Layout::default()), Preset::Custom);
        let at = handle_at(&format!("appbar:edit:{}", spaces[0])).unwrap();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.step(&json!({"key":"Delete"})).unwrap();
        h.frames(3);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().any(|p| p.id == spaces[0]));
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(loaded.app_bar, h.app.toolbar_custom.app_bar);
        let done = crate::scenario::rect_of("appbar:done").unwrap();
        let presets = crate::scenario::rect_of("appbar:header:presets").unwrap();
        assert!((done.left() - presets.right() - 24.0).abs() <= 1.0);
        assert!(crate::scenario::rect_of("appbar:presets:divider").is_none());
    }

    #[test]
    fn app_bar_default_separator_drag_removal_reset_and_grab_cursors() {
        use crate::scenario::{Harness, handle_at, rect_of};
        use ui_kit::app_bar_items::{Layout, Preset};
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        assert!(rect_of("appbar:tile:file").is_none());
        assert!(rect_of("appbar:badge:file").is_none());
        for id in ["separator:1", "separator:2"] {
            assert!(handle_at(&format!("appbar:edit:{id}")).is_some());
        }
        let resting = rect_of("appbar:edit:separator:1").unwrap();
        let at = resting.center();
        h.step(&json!({"move":[at.x,at.y]})).unwrap();
        h.frames(8);
        assert_eq!(h.output.cursor_icon, app_bar::drag_cursor(false));
        assert_eq!(rect_of("appbar:edit:separator:1"), Some(resting), "hover lift cannot move the hit target");
        let press =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![press(at, true)]);
        let away = pos2(at.x, 650.0);
        h.frame_with(vec![egui::Event::PointerMoved(away)]);
        assert_eq!(h.output.cursor_icon, egui::CursorIcon::Grabbing);
        h.frame_with(vec![press(away, false)]);
        h.frames(3);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().any(|p| p.id == "separator:1"));
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(loaded.app_bar, h.app.toolbar_custom.app_bar);
        h.step(&json!({"click":{"handle":"appbar:reset"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.toolbar_custom.app_bar, Layout::default());
        let compact = rect_of("appbar:preset:Compact").unwrap();
        let custom = rect_of("appbar:preset:Custom").unwrap();
        assert!((custom.left() - compact.right() - 8.0).abs() <= 1.0);
        h.step(&json!({"click":{"handle":"appbar:preset:Custom"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.toolbar_custom.app_bar.preset(&Layout::default()), Preset::Default);
        h.step(&json!({"move":[20,17]})).unwrap();
        assert_eq!(h.output.cursor_icon, egui::CursorIcon::Default, "fixed logo keeps the ordinary cursor");
    }

    #[test]
    fn app_bar_edit_cards_paint_full_padding_and_keep_report_version_item_sizes() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.frames(6);
        let keys = ["appbar:file", "appbar:home", "appbar:save", "titlebar:preferences", "titlebar:report", "titlebar:version"];
        let before: Vec<_> = keys.iter().map(|key| crate::scenario::rect_of(key).unwrap().size()).collect();
        let saved = h.app.toolbar_custom.app_bar.clone();
        h.app.start("ui.appBarCustomize");
        h.frames(6);
        let after: Vec<_> = keys.iter().map(|key| crate::scenario::rect_of(key).unwrap().size()).collect();
        assert_eq!(before, after, "only separators change width; cards do not measure padding");
        assert_eq!(h.app.toolbar_custom.app_bar, saved);
        let mut leaves = Vec::new();
        for clipped in &h.shapes {
            tray_paint_leaves(&clipped.shape, &mut leaves);
        }
        for label in [tr!(h.app, "ui.report_a_bug").to_owned(), format!("v{}", crate::update::current_version())] {
            assert!(
                leaves
                    .iter()
                    .any(|shape| matches!(shape, egui::Shape::Text(text) if text.pos.y < app_bar::height(true) && text.galley.job.text == label)),
                "{label} still paints in the lit bar"
            );
        }
        for (zone, ids) in [("start", &["file", "home", "save"][..]), ("end", &["settings", "help", "report", "version"][..])] {
            let card = crate::scenario::rect_of(&format!("appbar:zone:{zone}")).unwrap();
            for id in ids {
                let item = crate::scenario::handle_at(&format!("appbar:edit:{id}")).unwrap();
                assert!(card.contains(item), "{id} is inside its section card");
                let key = match *id {
                    "settings" => "titlebar:preferences".to_owned(),
                    "report" => "titlebar:report".to_owned(),
                    "version" => "titlebar:version".to_owned(),
                    _ => format!("appbar:{id}"),
                };
                let body = crate::scenario::rect_of(&key).unwrap();
                assert!(
                    (body.top() - card.top() - ui_kit::app_bar_layout::application::CARD_PADDING).abs() < 0.1
                        || body.height() == app_bar::PILL_HEIGHT
                );
            }
            let zone_id = if zone == "start" { ui_kit::app_bar_items::Zone::Start } else { ui_kit::app_bar_items::Zone::End };
            let last = h
                .app
                .toolbar_custom
                .app_bar
                .items
                .iter()
                .filter(|item| item.zone == zone_id)
                .filter_map(|item| crate::scenario::rect_of(&format!("appbar:edit:{}", item.id)))
                .map(|rect| rect.right())
                .fold(f32::NEG_INFINITY, f32::max);
            assert!((last + ui_kit::app_bar_layout::application::CARD_PADDING - card.right()).abs() < 0.1);
            let captions = if h.app.custom_titlebar { crate::window_chrome::WIDTH } else { 0.0 };
            assert!(card.right() <= 1280.0 - captions + 0.1);
            if let Some(tab) = crate::scenario::rect_of("tab:close:0") {
                assert!(!card.intersects(tab));
            }
        }
    }

    #[test]
    fn app_bar_repeatable_separator_and_documents_tray_edits_persist() {
        use ui_kit::app_bar_items::{Layout, Preset, Zone};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        crate::app_bar_custom::run(&mut h.app, &json!({"item":"documents","action":"hide"}));
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        h.step(&json!({"click":{"handle":"appbar:tile:documents"}})).unwrap();
        h.frames(3);
        let documents = h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "documents").unwrap();
        assert!(documents.shown && documents.zone == Zone::End);
        for _ in 0..2 {
            h.step(&json!({"click":{"handle":"appbar:tile:separator"}})).unwrap();
            h.frames(3);
        }
        assert_eq!(h.app.toolbar_custom.app_bar.items.iter().filter(|p| p.id.starts_with("separator:")).count(), 4);
        assert!(crate::scenario::rect_of("appbar:badge:separator").is_none(), "repeatable tile never gets checked");
        let tile = crate::scenario::handle_at("appbar:tile:separator").unwrap();
        let settings = crate::scenario::handle_at("titlebar:preferences").unwrap();
        h.step(&json!({"drag":[[tile.x,tile.y],[settings.x,settings.y]]})).unwrap();
        h.frames(4);
        let ids: Vec<_> = h.app.toolbar_custom.app_bar.items.iter().filter(|p| p.id.starts_with("separator:")).map(|p| p.id.clone()).collect();
        assert_eq!(ids.len(), 5, "dragging the template creates another unique object");
        let id = ids.last().unwrap();
        let separator = crate::scenario::handle_at(&format!("appbar:edit:{id}")).unwrap();
        h.step(&json!({"drag":[[separator.x,separator.y],[separator.x,650.0]]})).unwrap();
        h.frames(4);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().any(|p| &p.id == id));
        assert_eq!(h.app.toolbar_custom.app_bar.preset(&Layout::default()), Preset::Custom);
        let before = h.app.toolbar_custom.app_bar.clone();
        h.step(&json!({"click":{"handle":"appbar:preset:Custom"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar, before);
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(loaded.app_bar, before);
        h.step(&json!({"click":{"handle":"appbar:preset:Compact"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.toolbar_custom.app_bar.preset(&Layout::default()), Preset::Compact);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().any(|p| p.id.starts_with("separator:")));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar_customizing);
    }

    fn tray_paint_leaves<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        if let egui::Shape::Vec(shapes) = shape {
            for shape in shapes {
                tray_paint_leaves(shape, out);
            }
        } else {
            out.push(shape);
        }
    }

    #[test]
    fn app_bar_tray_card_columns_header_footer_and_short_labels_stay_bounded() {
        use crate::scenario::rect_of;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("ui.appBarCustomize");
        for pixel_width in [1280, 800] {
            let resized = h.call("ui.resize", json!({"width":pixel_width,"height":720}));
            assert_eq!(resized["ok"], true, "{resized}");
            let width = pixel_width as f32;
            h.frames(6);
            let card = rect_of("appbar:tray").unwrap();
            assert!((card.width() - 1040.0_f32.min(width - 24.0)).abs() <= 2.0, "{card:?}");
            assert!((card.center().x - width / 2.0).abs() <= 1.0, "the card is centred: {card:?}");
            assert!((card.top() - app_bar::height(true) - 12.0).abs() <= 1.0);
            let mut tiles = Vec::new();
            for (column, ids) in [
                (0, &["documents", "home", "save", "undo", "redo", "assistant", "settings", "help"][..]),
                (1, &["report", "donate", "discord", "version"][..]),
                (2, &["separator", "space"][..]),
            ] {
                let bounds = rect_of(&format!("appbar:column:{column}")).unwrap();
                assert!(card.contains_rect(bounds));
                for id in ids {
                    let tile = rect_of(&format!("appbar:tile:{id}")).unwrap();
                    assert!(bounds.contains_rect(tile), "{id} stays inside column {column}: {tile:?}/{bounds:?}");
                    assert!(tiles.iter().all(|r: &Rect| !r.intersects(tile)), "{id} overlaps a tile");
                    assert!(rect_of(&format!("appbar:cell:{id}")).unwrap().width() >= 74.0);
                    if let Some(badge) = rect_of(&format!("appbar:badge:{id}")) {
                        assert!(bounds.contains_rect(badge), "{id}'s badge stays inside its column");
                    }
                    tiles.push(tile);
                }
            }
            let first = rect_of("appbar:column:0").unwrap();
            let next = rect_of("appbar:column:1").unwrap();
            assert!((first.width() - next.width()).abs() < 0.01);
            assert!((next.left() - first.right() - 26.0).abs() < 0.01);
            let done = rect_of("appbar:done").unwrap();
            let presets = rect_of("appbar:header:presets").unwrap();
            assert!((done.height() - 32.0).abs() < 0.1);
            assert!((done.center().y - presets.center().y).abs() < 0.1);
            assert!(presets.right() < done.left());
            let reset = rect_of("appbar:reset").unwrap();
            let keys = rect_of("appbar:footer:keys").unwrap();
            let check = rect_of("appbar:footer:check").unwrap();
            assert_eq!(reset.center().y, keys.center().y);
            assert_eq!(check.center().y, keys.center().y);
            assert!(reset.right() <= keys.left() && keys.right() <= check.left());
            let mut shapes = Vec::new();
            for clipped in &h.shapes {
                tray_paint_leaves(&clipped.shape, &mut shapes);
            }
            let t = solidcraft_theme::Tokens::get();
            let shared = Container::floating_card(Surface::Panel).frame(&h.ctx, t.panel, ui_kit::frame::Side::Left);
            let panel = shapes.iter().position(|shape| matches!(shape, egui::Shape::Rect(r) if (r.rect.width() - card.width()).abs() <= 2.0 && r.rect.contains(card.center()) && r.fill == shared.fill && r.stroke == shared.stroke && r.corner_radius == shared.corner_radius)).expect("the shared panel fill, alpha, border and radius back the tray");
            let scrim = shapes.iter().position(|shape| matches!(shape, egui::Shape::Rect(r) if r.rect.top() == app_bar::height(true) && r.rect.bottom() == 720.0 && r.rect.width() == width && r.fill.a() > 0)).expect("the scrim is painted");
            assert!(scrim < panel, "the card paints above the scrim");
            for (id, label) in [("assistant", "Assistant"), ("settings", "Settings"), ("home", "Start page")] {
                let bounds = rect_of(&format!("appbar:label:{id}")).unwrap();
                assert!(
                    shapes.iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.job.text == label && bounds.contains(text.pos))),
                    "short name {label} is painted below its own cell"
                );
            }
            let save_cell = rect_of("appbar:cell:save").unwrap();
            assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty() && mesh.vertices.iter().all(|v| save_cell.contains(v.pos) && v.color.a() <= 160) && mesh.vertices.iter().any(|v| v.color.a() >= 100))), "the checked Save icon remains visible at half opacity");
            let saved = h.app.toolbar_custom.app_bar.clone();
            h.step(&json!({"click":[2,710]})).unwrap();
            h.frames(3);
            assert_eq!(h.app.toolbar_custom.app_bar, saved);
            assert_eq!(
                h.ctx.layer_id_at(card.center()).unwrap().id,
                egui::Id::unique("sc_appbar_tray"),
                "clicking the scrim cannot lift it above the card"
            );
        }
    }

    #[test]
    fn app_bar_editing_hides_only_the_inner_view_plus() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_views_as_tabs = true;
        // The classic strip, whose design pill has its close button: the clear view tabs (#19640)
        // leave it out of the pill.
        h.app.preferences.clear_view_tabs = false;
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.frames(4);
        assert!(crate::scenario::rect_of("tab:view_new").is_some(), "normal mode keeps Open another view");
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        assert!(crate::scenario::rect_of("tab:view_new").is_none());
        assert!(crate::scenario::handle_at("tab:new").is_some());
        assert!(crate::scenario::rect_of("tab:close:0").is_some());
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        assert!(crate::scenario::rect_of("tab:view_new").is_some(), "the view control returns on leaving edit mode");
    }

    #[test]
    fn app_bar_right_click_opens_the_shared_menu_and_hides_the_target() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(h.app.session.revision);
        h.call("ui.resize", json!({"width":1920,"height":720}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:save"},"button":"right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.menu.target, crate::context_menu::Target::AppBar { id: Some("save".into()) });
        h.step(&json!({"widget":"Hide"})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().shown);
        h.step(&json!({"click":{"handle":"appbar:file"},"button":"right"})).unwrap();
        h.frames(2);
        let rows = crate::context_menu::items(&h.app, &h.app.menu.target);
        assert_eq!(rows.len(), 7);
        assert!(!rows[0].enabled, "File can move but cannot be hidden");
        assert_eq!(rows[6].id, "ui.appBarCustomize");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":[1000,17],"button":"right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.menu.target, crate::context_menu::Target::AppBar { id: None });
        assert_eq!(crate::context_menu::items(&h.app, &h.app.menu.target).len(), 2);
        assert!(h.app.home.open);
    }

    #[test]
    fn app_bar_customize_dispatch_opens_only_on_interactive_start() {
        let mut h = crate::scenario::Harness::new();
        let before = (h.app.session.doc.to_json(), h.app.session.revision);
        let reply = h.call("engine.execute", json!({"command":"UI.APPBARCUSTOMIZE","params":{}}));
        assert_eq!(reply["result"], json!({"available":true}));
        assert!(!h.app.toolbar_custom.app_bar_customizing);
        assert!(h.app.dialog.is_none());
        h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        let invalid = h.call("engine.execute", json!({"command":"ui.appBarCustomize","params":{"open":true}}));
        assert_eq!(invalid["ok"], false);
        assert!(!h.app.toolbar_custom.app_bar_customizing);
        let reply = h.call("ui.start", json!({"command":"ui.appBarCustomize"}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(h.app.toolbar_custom.app_bar_customizing);
        h.call("ui.start", json!({"command":"ui.appBarCustomize"}));
        assert!(!h.app.toolbar_custom.app_bar_customizing, "the command toggles edit mode");
        assert!(file_rows(&h.app).iter().any(|row| row.label == "Settings" && row.children.iter().any(|item| item.id == "ui.appBarCustomize")));
        run_file_row(&mut h.app, "ui.appBarCustomize");
        assert!(h.app.toolbar_custom.app_bar_customizing);
        h.app.toolbar_custom.app_bar_customizing = false;
        h.app.home.open = false;
        assert!(crate::shortcut_box::search(&h.app, "Customize App Bar").iter().any(|row| row.0 == "ui.appBarCustomize"));
        h.call("ui.palette", json!({"text":"Customize App Bar"}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"menu:ui.appBarCustomize"}})).unwrap();
        h.frames(2);
        assert!(h.app.toolbar_custom.app_bar_customizing);
        assert_eq!((h.app.session.doc.to_json(), h.app.session.revision), before);
        assert!(h.app.dialog.is_none());
    }

    #[test]
    fn app_bar_tray_preset_add_remove_and_done_persist_live() {
        use ui_kit::app_bar_items::{Layout, Preset};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1280,"height":1000}));
        h.app.start("ui.appBarCustomize");
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:preset:Minimal"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar.preset(&Layout::default()), Preset::Minimal);
        let expected = h.app.toolbar_custom.app_bar.clone(); // Object ids are intentionally fresh.
        let home = crate::scenario::handle_at("appbar:tile:home").unwrap();
        h.step(&json!({"drag":[[home.x,home.y],[home.x,700.0]]})).unwrap();
        h.frames(12);
        assert_eq!(h.app.toolbar_custom.app_bar, expected, "a tray drop outside the bar returns without adding");
        h.step(&json!({"drag":[[home.x,home.y],[home.x+2.0,home.y+1.0]]})).unwrap();
        h.frames(2);
        let home = h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "home").unwrap();
        assert!(home.shown && home.zone == ui_kit::app_bar_items::Zone::End);
        let save = crate::scenario::handle_at("appbar:edit:save").unwrap();
        h.step(&json!({"drag":[[save.x,save.y],[save.x,600.0]]})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().shown);
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(loaded.app_bar, h.app.toolbar_custom.app_bar);
        h.step(&json!({"click":{"handle":"appbar:done"}})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar_customizing);
    }

    #[test]
    fn app_bar_direct_drag_reorders_crosses_zones_and_rejects_locked_targets() {
        use crate::scenario::{Harness, handle_at};
        use ui_kit::app_bar_items::Zone;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1920,"height":720}));
        h.app.start("ui.appBarCustomize");
        h.frames(3);
        let save = handle_at("appbar:save").unwrap();
        let settings = handle_at("titlebar:preferences").unwrap();
        h.step(&json!({"drag":[[save.x,save.y],[settings.x - 10.0, settings.y]]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().zone, Zone::End);
        let save = handle_at("appbar:save").unwrap();
        let layout = h.app.toolbar_custom.app_bar.clone();
        h.step(&json!({"drag":[[save.x,save.y],[20.0,17.0]]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar, layout, "the logo rejects a drop");
        h.frames(12);
        // Escape cancels an active drag through release, so the source click cannot run too.
        let press =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![egui::Event::PointerMoved(save), press(save, true)]);
        let undo = handle_at("appbar:undo").unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(undo)]);
        h.frames(12);
        let hit = crate::scenario::rect_of("appbar:edit:save").unwrap();
        let body = Rect::from_center_size(hit.center(), vec2(hit.width(), app_bar::ITEM_HEIGHT));
        let mut shapes = Vec::new();
        for clipped in &h.shapes {
            tray_paint_leaves(&clipped.shape, &mut shapes);
        }
        assert!(shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if (r.rect.min - body.min).length() < 0.1 && (r.rect.max - body.max).length() < 0.1 && r.stroke == Stroke::new(1.0, Tokens::get().accent) && r.corner_radius == egui::CornerRadius::same(app_bar::ITEM_RADIUS))), "placement uses the real item's rounded accent border at {body:?}; outlines {:?}", shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = s { (r.stroke.width == 1.0 && r.stroke.color == Tokens::get().accent).then_some(r.rect) } else { None }).collect::<Vec<_>>());
        h.frame_with(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        h.frame_with(vec![press(undo, false)]);
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar, layout, "Escape discards the move");
        assert!(h.app.toolbar_custom.app_bar_customizing, "Escape during a drag keeps edit mode");
    }

    #[test]
    fn app_bar_tiny_drag_stays_a_home_click() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(3);
        let home = crate::scenario::handle_at("appbar:home").unwrap();
        let layout = h.app.toolbar_custom.app_bar.clone();
        h.step(&json!({"drag":[[home.x,home.y],[home.x+2.0,home.y+1.0]]})).unwrap();
        h.frames(2);
        assert!(h.app.home.open);
        assert_eq!(h.app.toolbar_custom.app_bar, layout);
    }

    #[test]
    fn app_bar_tray_drag_adds_file_moves_and_springs_back_over_home() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(h.app.session.revision);
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        crate::app_bar_custom::run(&mut h.app, &json!({"item":"save","action":"hide"}));
        h.app.start("ui.appBarCustomize");
        h.frames(3);
        let save = crate::scenario::handle_at("appbar:tile:save").unwrap();
        let settings = crate::scenario::handle_at("titlebar:preferences").unwrap();
        h.step(&json!({"drag":[[save.x,save.y],[settings.x-10.0,settings.y]]})).unwrap();
        h.frames(2);
        let save = h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap();
        assert!(save.shown && save.zone == ui_kit::app_bar_items::Zone::End);
        let file = crate::scenario::handle_at("appbar:edit:file").unwrap();
        let settings = crate::scenario::handle_at("titlebar:preferences").unwrap();
        h.step(&json!({"drag":[[file.x,file.y],[settings.x-10.0,settings.y]]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "file").unwrap().zone, ui_kit::app_bar_items::Zone::End);
        let saved = h.app.toolbar_custom.app_bar.clone();
        let file = crate::scenario::handle_at("appbar:edit:file").unwrap();
        h.step(&json!({"drag":[[file.x,file.y],[file.x,600.0]]})).unwrap();
        h.frames(12);
        assert_eq!(h.app.toolbar_custom.app_bar, saved, "File returns instead of being removed");
        assert!(h.app.home.open, "the editor also operates over Home");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar_customizing && h.app.home.open, "Escape closes the editor and keeps Home");
    }

    #[test]
    fn app_bar_tray_keyboard_and_scrim_do_not_reach_the_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.start("ui.appBarCustomize");
        h.frames(3);
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let defaults = h.app.toolbar_custom.app_bar.clone();
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("appbar_edit", "save"))));
        h.frame_with(vec![key(egui::Key::ArrowRight, egui::Modifiers::ALT)]);
        assert_ne!(h.app.toolbar_custom.app_bar, defaults);
        h.frame_with(vec![key(egui::Key::Delete, egui::Modifiers::NONE)]);
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().shown);
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("appbar_tile", "save"))));
        h.frame_with(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        h.frames(2);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "save").unwrap().shown);
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("appbar_edit", "file"))));
        h.frame_with(vec![key(egui::Key::Delete, egui::Modifiers::NONE)]);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "file").unwrap().shown);
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":[800,900]})).unwrap();
        h.frames(2);
        assert!(h.app.toolbar_custom.app_bar_customizing);
        assert_eq!(h.app.session.doc.to_json(), before);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.toolbar_custom.app_bar_customizing);
    }

    #[test]
    fn app_bar_reset_command_runs_from_control_and_the_palette_without_a_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(h.app.session.revision);
        assert!(h.app.home.open && h.app.session.doc.features.is_empty());
        crate::toolbar_custom::quick_add(&mut h.app, "solid.box").unwrap();
        h.app.preferences.show_donate_button = false;
        h.app.preferences.show_discord_button = false;
        h.app.preferences.ai_toolbar_button = false;
        // Reset restores canonical defaults, including the optional quick-access divider;
        // adding a quick command to an existing list does not recreate removed dividers.
        let defaults = ui_kit::app_bar_items::Layout::default_for(h.app.toolbar_custom.quick_access.iter().map(String::as_str));
        let mut custom = defaults.clone();
        custom.items.reverse();
        custom.items.iter_mut().find(|p| p.id == "save").unwrap().shown = false;
        custom.items.iter_mut().find(|p| p.id == "quick:solid.box").unwrap().zone = ui_kit::app_bar_items::Zone::End;
        let before = (h.app.session.doc.to_json(), h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let row = crate::shortcut_box::search(&h.app, "Reset App Bar").into_iter().find(|row| row.0 == "ui.appBarReset").unwrap();
        assert_eq!(row.1, "Reset App Bar");
        assert!(solidcraft_engine_app::find_command(row.0).unwrap().info(&h.app.session).enabled);
        h.app.toolbar_custom.apply_app_bar(custom.clone());
        h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        let invalid = h.call("engine.execute", json!({"command":"ui.appBarReset","params":{"reset":false}}));
        assert_eq!(invalid["ok"], false, "{invalid}");
        assert_eq!(h.app.toolbar_custom.app_bar, custom, "validation precedes the UI effect");
        let result = h.call("engine.execute", json!({"command":"UI.APPBARRESET","params":{}}));
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["result"], json!({"reset":true}));
        assert_eq!(h.app.toolbar_custom.app_bar, defaults);
        assert!(h.app.home.open);
        h.app.toolbar_custom.apply_app_bar(custom.clone());
        let started = h.call("ui.start", json!({"command":"ui.appBarReset"}));
        assert_eq!(started["ok"], true, "{started}");
        assert_eq!(h.app.toolbar_custom.app_bar, defaults);
        assert!(h.app.home.open);
        // The existing palette is rendered in the editor. No design is loaded or created.
        h.app.home.open = false;
        h.app.toolbar_custom.apply_app_bar(custom);
        h.call("ui.palette", json!({"text":"Reset App Bar"}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"menu:ui.appBarReset"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.toolbar_custom.app_bar, defaults, "the palette reaches the registered UI dispatch");
        assert!(h.app.dialog.is_none() && h.app.tool.is_none());
        assert!(!h.app.preferences.show_donate_button && !h.app.preferences.show_discord_button && !h.app.preferences.ai_toolbar_button);
        assert_eq!((h.app.session.doc.to_json(), h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), before);
    }

    #[test]
    fn a_pill_the_policy_shows_stays_on_the_bar_through_every_hide() {
        let _language = solidcraft_ui_text::scope("en");
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        h.call("ui.resize", json!({"width":1920,"height":720}));
        h.app.preferences.show_discord_button = true;
        h.app.policy = crate::policy::Policy::from_json(r#"{"ShowDonateButton": 1}"#);
        crate::policy::enforce(&mut h.app);
        h.app.toolbar_custom.reset_app_bar();
        h.frames(3);
        assert!(crate::scenario::rect_of("titlebar:kofi").is_some(), "the policy shows the pill");
        let refused = "Set by your organization";
        let hide_row = |app: &crate::SolveApp, id: &str| {
            crate::app_bar_custom::items(app, Some(id))
                .into_iter()
                .find(|row| row.params == Some(json!({"item":id,"action":"hide"})))
                .unwrap()
                .enabled
        };
        assert!(!hide_row(&h.app, "donate"), "the right-click Hide row is off");
        assert!(hide_row(&h.app, "discord"));
        // The pill's ×, the edit menu's Hide (also Delete and dragging it off) and a preset that
        // leaves it out: each keeps the pill and says why.
        h.step(&json!({"click":{"handle":"titlebar:kofi:hide"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("titlebar:kofi").is_some());
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains(refused)), "{:?}", h.app.status);
        h.app.status = None;
        crate::app_bar_custom::run(&mut h.app, &json!({"item":"donate","action":"hide"}));
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains(refused)), "{:?}", h.app.status);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "donate").unwrap().shown, "the saved layout is unchanged");
        crate::app_bar_custom::preset(&mut h.app, ui_kit::app_bar_items::Preset::Minimal);
        h.frames(3);
        assert!(crate::scenario::rect_of("titlebar:kofi").is_some(), "a preset that hides it does not");
        assert!(crate::scenario::rect_of("titlebar:discord").is_none(), "the preset still hides the unlocked pill");
        // In customize mode, Delete on the focused pill and dragging it off the bar keep it too.
        h.app.toolbar_custom.reset_app_bar();
        h.app.start("ui.appBarCustomize");
        h.frames(4);
        let at = crate::scenario::handle_at("appbar:edit:donate").unwrap();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.step(&json!({"key":"Delete"})).unwrap();
        h.frames(3);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "donate").unwrap().shown, "Delete keeps it");
        let at = crate::scenario::rect_of("appbar:edit:donate").unwrap().center();
        let press =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![press(at, true)]);
        let away = pos2(at.x, 650.0);
        h.frame_with(vec![egui::Event::PointerMoved(away)]);
        h.frame_with(vec![press(away, false)]);
        h.frames(30);
        assert!(h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "donate").unwrap().shown, "dragging it off keeps it");
        assert!(crate::scenario::rect_of("appbar:edit:donate").is_some(), "it is back on the bar");
        h.step(&json!({"click":{"handle":"appbar:done"}})).unwrap();
        h.frames(3);
        // A pill the policy does not lock hides as before.
        h.app.toolbar_custom.reset_app_bar();
        h.frames(3);
        h.app.status = None;
        h.step(&json!({"click":{"handle":"titlebar:discord:hide"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("titlebar:discord").is_none());
        assert!(h.app.status.as_ref().is_none_or(|s| !s.0.contains(refused)), "{:?}", h.app.status);
        assert!(h.app.preferences.show_discord_button, "bar hiding edits the placement only");
    }

    #[test]
    fn app_bar_layout_and_legacy_visibility_switches_both_gate_drawing() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1920,"height":720}));
        for flags in 0..8 {
            h.app.preferences.show_donate_button = flags & 1 != 0;
            h.app.preferences.show_discord_button = flags & 2 != 0;
            h.app.preferences.ai_toolbar_button = flags & 4 != 0;
            h.app.toolbar_custom.load(&json!({"version":3,"quick_access":["solid.box"]}));
            h.frames(2);
            assert_eq!(crate::scenario::rect_of("titlebar:kofi").is_some(), flags & 1 != 0);
            assert_eq!(crate::scenario::rect_of("titlebar:discord").is_some(), flags & 2 != 0);
            if flags & 4 == 0 {
                assert!(crate::scenario::rect_of("titlebar:assistant").is_none());
            }
        }
        h.app.preferences.show_donate_button = false;
        h.app.preferences.show_discord_button = false;
        h.app.preferences.ai_toolbar_button = false;
        h.frames(3);
        for id in ["titlebar:kofi", "titlebar:discord", "titlebar:assistant"] {
            assert!(crate::scenario::rect_of(id).is_none(), "{id}");
        }
        // A layout reset preserves the old preferences, including after migrating old pins.
        crate::toolbar_custom::run(&mut h.app, "ui.appBarReset", &json!({}));
        assert!(!h.app.preferences.show_donate_button && !h.app.preferences.show_discord_button && !h.app.preferences.ai_toolbar_button);
        h.app.preferences.show_donate_button = true;
        h.app.preferences.show_discord_button = true;
        let mut custom = h.app.toolbar_custom.app_bar.clone();
        custom.items.iter_mut().find(|p| p.id == "donate").unwrap().shown = false;
        h.app.toolbar_custom.apply_app_bar(custom);
        h.frames(3);
        assert!(crate::scenario::rect_of("titlebar:kofi").is_none());
        assert!(h.app.preferences.show_donate_button);
        h.app.toolbar_custom.reset_app_bar();
        h.frames(2);
        for id in ["kofi", "discord"] {
            let handle = format!("titlebar:{id}:hide");
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            h.frames(2);
            let item = if id == "kofi" { "donate" } else { id };
            assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == item).unwrap().shown);
            assert!((crate::links::by_id(id).unwrap().shown)(&h.app.preferences), "bar hiding edits the placement only");
        }
        let mut custom = h.app.toolbar_custom.app_bar.clone();
        for p in &mut custom.items {
            if p.id == "save" || p.id == "quick:solid.box" {
                p.shown = false;
            }
            if p.id == "settings" {
                p.zone = ui_kit::app_bar_items::Zone::Start;
            }
        }
        h.app.toolbar_custom.apply_app_bar(custom);
        h.frames(3);
        assert!(crate::scenario::rect_of("appbar:save").is_none());
        assert!(crate::scenario::rect_of("appbar:quick:solid.box").is_none());
        let settings = crate::scenario::rect_of("titlebar:preferences").unwrap();
        let tabs = crate::scenario::rect_of("tab:design:0").unwrap();
        assert!(settings.right() <= tabs.left());
    }

    #[test]
    fn sketch_plugin_overflow_keeps_its_commands_before_the_finish_group() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let root = h.dir.join("plugins-slots");
        let package = root.join("workshop-helper");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("entry.wasm"), []).unwrap();
        std::fs::write(
            package.join("plugin.json"),
            json!({
                "id":"workshop-helper","name":"Workshop helper","version":"1.0","capabilities":["commands@0.1"],
                "runtime":{"module":"entry.wasm","commands":[],"entries":[{
                    "name":"measure","effect":"read",
                    "input_schema":{"type":"object","properties":{"length":{"type":"number","default":12}}},
                    "slots":[{"kind":"ribbon","name":"Sketch"}]
                }]}
            })
            .to_string(),
        )
        .unwrap();
        h.app.session.plugin_state.plugins_dir = Some(root);
        crate::plugin_slots::invalidate(&mut h.app);
        crate::plugin_slots::refresh(&mut h.app);
        crate::plugin_slots::wait_for_discovery(&mut h.app);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let hidden = [1000, 800, 600, 400].into_iter().any(|width| {
            h.call("ui.resize", json!({"width":width,"height":2000}));
            h.frames(3);
            crate::scenario::rect_of("panel:SKETCH:plugin:workshop-helper").is_none() && crate::scenario::rect_of("toolbar:overflow").is_some()
        });
        assert!(hidden, "the plugin group is in overflow while Finish Sketch retains its room");
        assert!(crate::scenario::rect_of("panel:SKETCH:FINISH SKETCH").is_some());
        let sketch = h.app.session.active_sketch;
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":{"handle":"toolbar:overflow"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Workshop helper"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("menu:workshop-helper.measure").is_some(), "plugin overflow keeps its own definition");
        assert!(crate::scenario::rect_of("dropdown:sketch.finish").is_none(), "Finish Sketch commands cannot replace plugin entries");
        h.step(&json!({"click":{"handle":"menu:workshop-helper.measure"}})).unwrap();
        let dialog = h.app.plugin_menu.dialog().expect("the plugin's own input dialog opens");
        assert_eq!(dialog.entry, "measure");
        assert_eq!(dialog.ready(&h.app), Ok(json!({"length":12.0})));
        assert_eq!(h.app.session.active_sketch, sketch, "the click does not finish the sketch");
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.session.plugin_state.packages.is_empty(), "opening an entry never executes its wasm");
    }

    #[test]
    fn plugins_host_menu_and_ribbon_slots_show_identity_and_obey_disabled_policy() {
        let mut h = crate::scenario::Harness::new();
        let root = h.dir.join("plugins-slots");
        let package = root.join("workshop-helper");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("entry.wasm"), []).unwrap();
        std::fs::write(package.join("plugin.json"), json!({
            "id":"workshop-helper", "name":"Workshop helper", "version":"1.0", "capabilities":["commands@0.1"],
            "runtime":{"module":"entry.wasm","commands":[],"entries":[
                {"name":"measure","effect":"read","input_schema":{"type":"object","properties":{"length":{"type":"number","default":12}}},
                 "slots":[{"kind":"menu","name":"File"},{"kind":"ribbon","name":"Inspect"}]},
                {"name":"report","effect":"read","slots":[{"kind":"menu","name":"Help"},{"kind":"menu","name":"Manufacturing"},{"kind":"ribbon","name":"Inspect"}]}
            ]}
        }).to_string()).unwrap();
        h.app.session.plugin_state.plugins_dir = Some(root);
        crate::plugin_slots::invalidate(&mut h.app);
        crate::plugin_slots::refresh(&mut h.app);
        crate::plugin_slots::wait_for_discovery(&mut h.app);
        let file = crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Menu("File"));
        assert_eq!(file[0].label, "Workshop helper · measure");
        assert_eq!(
            file_rows(&h.app).iter().filter(|item| item.children.is_empty()).find(|i| i.id == "workshop-helper.measure").unwrap().icon,
            "prefs_plugins"
        );
        assert_eq!(crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Menu("Help"))[0].label, "Workshop helper · report");
        assert!(crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Menu("Manufacturing")).is_empty());
        assert!(crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Menu("Plugins")).is_empty());
        assert!(!crate::workspace::visible_tabs(&h.app).contains(&"PLUGINS"), "there is no separate Plugins tab");
        assert_eq!(crate::plugin_slots::ribbon_name("sHeEt MeTaL"), Some("SHEET METAL"));
        assert_eq!(crate::plugin_slots::ribbon_name("Sketch"), Some("SKETCH"));
        assert_eq!(crate::plugin_slots::ribbon_name("Model"), None, "Model's Plugins group already lists every command");
        let mut inspect = false;
        crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
            let groups = crate::plugin_slots::ribbon_groups(&h.app, ui, "INSPECT");
            let group = groups[0].group(ui);
            assert_eq!(group.label, "Workshop helper");
            assert_eq!(group.buttons[0].name, "Workshop helper · measure");
            assert_eq!(group.buttons[0].icon, "prefs_plugins");
            inspect = true;
        });
        assert!(inspect);
        h.app.home.open = false;
        h.app.preferences.ribbon_tabs_only = false;
        h.app.ui.tab = "INSPECT".into();
        h.frames(3);
        for follow_hover in [false, true] {
            h.app.preferences.ribbon_menus_follow_hover = follow_hover;
            h.step(&json!({"click":{"handle":"panel:INSPECT:plugin:workshop-helper"}})).unwrap();
            h.frames(3);
            let open_key = egui::Id::unique("sc_panel_open");
            let popup = h.ctx.data(|data| data.get_temp::<egui::Id>(open_key));
            assert!(popup.is_some(), "plugin panel menu opens (follow hover: {follow_hover})");
            h.step(&json!({"move":{"handle":"menu:workshop-helper.report"}})).unwrap();
            h.frames(3);
            assert_eq!(
                h.ctx.data(|data| data.get_temp::<egui::Id>(open_key)),
                popup,
                "moving into the plugin popup keeps it open (follow hover: {follow_hover})"
            );
            let outside = h.app.viewport.rect.unwrap().right_bottom() - vec2(40.0, 60.0);
            h.step(&json!({"click":[outside.x,outside.y]})).unwrap();
            h.frames(3);
            assert!(h.ctx.data(|data| data.get_temp::<egui::Id>(open_key)).is_none(), "an outside click closes the plugin popup");
            for handle in ["menu:workshop-helper.report", "panel:INSPECT:plugin:workshop-helper"] {
                h.step(&json!({"click":{"handle":"panel:INSPECT:plugin:workshop-helper"}})).unwrap();
                h.frames(3);
                assert!(h.ctx.data(|data| data.get_temp::<egui::Id>(open_key)).is_some());
                h.step(&json!({"move":{"handle":handle}})).unwrap();
                h.frames(3);
                assert!(h.ctx.data(|data| data.get_temp::<egui::Id>(open_key)).is_some(), "hovering {handle} keeps the popup open");
                h.step(&json!({"key":"Escape"})).unwrap();
                h.frames(3);
                assert!(
                    h.ctx.data(|data| data.get_temp::<egui::Id>(open_key)).is_none(),
                    "Escape closes the plugin popup over {handle} (follow hover: {follow_hover})"
                );
            }
        }
        h.app.ui.tab = "MODEL".into();
        // Tall enough for the whole File menu (Export SDF Model made it a row longer), so the
        // plugin's row at its foot is on screen without scrolling the menu.
        h.call("ui.resize", json!({"width":1600,"height":1600}));
        h.frames(3);
        // The plugin slot is the File menu's last row, and Revert to Saved made the menu one row taller:
        // in the default 1600 x 1000 window it would sit below the fold, so give the window room.
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:file"}})).unwrap();
        h.step(&json!({"widget":"Workshop helper · measure"})).unwrap();
        h.frames(2);
        let slot_dialog = h.app.plugin_menu.dialogs.pop().expect("a File slot click opens the Plugins entry dialog");
        assert_eq!(slot_dialog.entry, "measure");
        assert_eq!(slot_dialog.ready(&h.app), Ok(json!({"length":12.0})));
        crate::plugin_menu::open_entry(&mut h.app, 0, 0);
        let menu_dialog = h.app.plugin_menu.dialogs.pop().unwrap();
        assert_eq!(slot_dialog.fields, menu_dialog.fields);
        assert_eq!(slot_dialog.plugin.approval, menu_dialog.plugin.approval);
        assert_eq!(slot_dialog.plugin.path, menu_dialog.plugin.path);
        assert_eq!(slot_dialog.label, menu_dialog.label);
        assert!(h.app.session.plugin_state.packages.is_empty(), "opening a dialog does not inspect or execute an entry");
        assert!(h.app.control_held.is_empty());
        h.app.ui.tab = "INSPECT".into();
        h.frames(3);
        h.step(&json!({"click":{"handle":"button:workshop-helper.report"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.plugin_menu.dialog().unwrap().entry, "report", "a ribbon slot opens the same entry dialog");
        h.app.plugin_menu.dialogs.clear();
        h.app.home.show(h.app.session.revision);
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:help"}})).unwrap();
        h.step(&json!({"widget":"Workshop helper · report"})).unwrap();
        h.frames(3);
        assert!(h.app.home.open, "the Help slot opens over Home");
        assert_eq!(h.app.plugin_menu.dialog().unwrap().entry, "report");
        assert!(crate::scenario::handle_at("plugin_dialog:run").is_some(), "the entry dialog is drawn while Home is open");
        h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.plugin_menu.dialogs.is_empty() && h.app.home.open);
        h.app.home.open = false;
        if let Ok(dir) = std::env::var("SOLIDCRAFT_PLUGINS_EVIDENCE") {
            let dir = std::path::PathBuf::from(dir);
            let dir = if dir.is_absolute() { dir } else { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir) };
            h.ctx = egui::Context::default();
            crate::fonts::setup_bundled_fonts(&h.ctx);
            let mut textures = std::collections::HashMap::new();
            for (capture, (filename, width, height)) in [
                ("plugin-host-slots.png", 1280., 720.),
                ("plugin-named-menu.png", 1280., 1000.),
                ("plugin-slot-dialog.png", 1280., 720.),
                ("plugin-slot-dialog-small.png", 800., 600.),
                ("plugin-ribbon-popup.png", 1280., 720.),
                ("plugin-ribbon-popup-small.png", 800., 600.),
            ]
            .into_iter()
            .enumerate()
            {
                h.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sc_file_menu"), capture == 1));
                if (2..4).contains(&capture) {
                    crate::plugin_slots::begin(&mut h.app, "workshop-helper.measure");
                } else if capture >= 4 {
                    h.app.plugin_menu.dialogs.clear();
                    h.app.ui.tab = "INSPECT".into();
                    h.ctx.data_mut(|data| data.remove::<egui::Id>(egui::Id::unique("sc_panel_open")));
                }
                for frame in 0..8 {
                    let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, height));
                    let events = if capture >= 4 && matches!(frame, 1..=2) {
                        let pos = crate::scenario::handle_at("panel:INSPECT:plugin:workshop-helper").unwrap();
                        if frame == 1 {
                            vec![egui::Event::PointerMoved(pos)]
                        } else {
                            [true, false]
                                .into_iter()
                                .map(|pressed| egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                })
                                .collect()
                        }
                    } else if capture >= 4 && frame == 4 {
                        vec![egui::Event::PointerMoved(crate::scenario::handle_at("menu:workshop-helper.report").unwrap())]
                    } else {
                        Vec::new()
                    };
                    let mut output = h.ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(bounds),
                            time: Some(h.ctx.input(|input| input.time) + 1. / 60.),
                            focused: true,
                            events,
                            ..Default::default()
                        },
                        |ui| h.app.ui(ui),
                    );
                    crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                    output.textures_delta.clear();
                    if frame == 7 {
                        let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                        std::fs::create_dir_all(&dir).unwrap();
                        image.save(std::path::Path::new(&dir).join(filename)).unwrap();
                    }
                }
            }
        }
        h.app.preferences.disabled_plugins.insert("workshop-helper".into());
        assert!(crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Menu("File")).is_empty());
        h.app.plugin_menu.dialogs.clear();
        run_file_row(&mut h.app, "workshop-helper.measure");
        assert!(h.app.plugin_menu.dialogs.is_empty(), "turned-off plugins cannot open a slot dialog");
        h.app.plugin_menu.listed = crate::plugin_menu::list(&h.app, h.app.session.plugin_state.plugins_dir().as_deref());
        assert!(h.app.plugin_menu.listed[0].disabled);
        assert_eq!(h.app.plugin_menu.listed[0].entries.len(), 2, "the Plugins menu keeps all disabled entries");
        assert!(crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Ribbon("INSPECT")).is_empty());
    }

    #[test]
    fn bar_hover_inks_and_dividers_remain_readable_in_both_themes() {
        fn luminance(c: Color32) -> f32 {
            let c = egui::Rgba::from(c);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        }
        fn contrast(a: Color32, b: Color32) -> f32 {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        for dark in [false, true] {
            for vision in solidcraft_theme::ColorVision::ALL {
                let t = Tokens::themed(dark, vision);
                for fill in [t.app_bar_hover, t.app_bar_hover_subtle, t.app_bar_hover_button, t.app_bar_hover_strong] {
                    let channel = |fg: u8, bg: u8| fg.saturating_add((u16::from(bg) * u16::from(255 - fill.a()) / 255) as u8);
                    let bg = Color32::from_rgb(channel(fill.r(), t.app_bar.r()), channel(fill.g(), t.app_bar.g()), channel(fill.b(), t.app_bar.b()));
                    assert!(contrast(t.app_bar_text, bg) >= 4.5, "dark={dark}, {vision:?}, {fill:?}");
                }
                assert!(contrast(t.app_bar_separator, t.app_bar) >= 3.0);
                assert!(contrast(t.app_bar, t.warning) >= 4.5, "approval counts need dark ink on amber");
            }
        }
    }

    /// Save writes on a worker thread: frames until it has finished.
    fn wait_for_save(h: &mut crate::scenario::Harness) {
        for _ in 0..500 {
            if h.app.saving.is_none() {
                break;
            }
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.frames(1);
    }

    #[test]
    fn save_button_uses_the_existing_save_flow_for_new_and_named_designs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"handle":"titlebar:save"}})).unwrap();
        wait_for_save(&mut h);
        let path = h.app.session.path.clone().expect("Save chooses a path for an untitled design");
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[10,0,0]})).unwrap();
        h.step(&json!({"click":{"handle":"titlebar:save"}})).unwrap();
        wait_for_save(&mut h);
        assert_eq!(h.app.session.path.as_deref(), Some(path.as_str()));
        let saved = solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved, *h.app.session.doc);
    }

    /// Download design says which file it handed over. The name is the English stitch
    /// diagnostic plus `.sc`, and German must not rewrite that name.
    #[cfg(unix)]
    #[test]
    fn german_download_status_keeps_a_stitch_diagnostic_file_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        // `{doc.name}.{DESIGN_EXT}` is the stitch file name. The sentence's period is the dot before `sc`.
        h.app.session.doc_mut().name = "Stitch result `A` remains open (boundary edges: 2)".into();
        h.app.services.download_design = Some(Box::new(|_, _| Ok(())));
        let name = format!("{}.{}", h.app.session.doc.name, solidcraft_engine::io::DESIGN_EXT);
        download_design(&mut h.app);
        let status = h.app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
        assert_eq!(status, format!("{name} heruntergeladen"));
    }
}

#[cfg(test)]
mod ribbon_label_tests {
    use super::*;

    #[test]
    fn catalog_ribbon_captions_match_the_translated_word_cased_headings() {
        for (language, model_captions) in [("en", ["Modify", "Arrange", "Construct"]), ("de", ["Ändern", "Anordnen", "Konstruktion"])] {
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.language = language.into();
            let _language = solidcraft_ui_text::scope(language);
            h.app.home.open = false;
            h.app.preferences.hidden_toolbar_tabs.clear();
            h.app.preferences.sketch_tab_always = true;
            for workspace in ["design", "drawing", "render"] {
                crate::workspace::enter(&mut h.app, workspace).unwrap();
                let frame = h.app.ui_runtime.describe_matching(&h.app, |m| m.as_str() == "catalog");
                let tabs = children(&frame.modules[0].root);
                if workspace == "render" {
                    let [tab] = tabs else { panic!("expected the Render tab") };
                    let NodeKind::Group { label: Some(title), .. } = &tab.kind else { panic!("missing Render title") };
                    assert_eq!(resolve(title), h.app.tr_label("Render"));
                    let jobs = &children(&children(tab)[0])[0];
                    let labels: Vec<_> = children(jobs).iter().filter_map(command_action).map(|(a, _)| resolve(&a.label)).collect();
                    assert_eq!(labels, [h.app.tr_label("Render"), h.app.tr_label("Cancel")]);
                    continue;
                }
                let visible = builtin_ribbon_tabs(&h.app);
                assert_eq!(tabs.len(), visible.len());
                crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
                    for (&tab, node) in visible.iter().zip(tabs) {
                        let NodeKind::Group { label: Some(title), .. } = &node.kind else { panic!("missing {tab} title") };
                        assert_eq!(resolve(title), ribbon_label(&h.app, tab), "{language} {tab}");
                        let panels = RibbonPanels::new(&h.app, ui, tab, children(node), ui.painter());
                        let row = panels.row(crate::workspace::tab_accent(&Tokens::get(), tab), true, None, "");
                        for (panel, ..) in ribbon_panels(&h.app, tab) {
                            let group = row.groups.iter().find(|g| g.name == panel).unwrap();
                            let caption = if exit_panel(tab, panel) { tr!(h.app, "ui.ribbon_exit").to_owned() } else { ribbon_label(&h.app, panel) };
                            assert_eq!(group.label, caption, "{language} {tab}/{panel}");
                        }
                        if tab == "MODEL" {
                            for (name, caption) in ["MODIFY", "ARRANGE", "CONSTRUCT"].into_iter().zip(model_captions) {
                                assert_eq!(row.groups.iter().find(|g| g.name == name).unwrap().label, caption);
                            }
                        }
                    }
                });
            }
        }
    }

    #[test]
    fn catalog_ribbon_buttons_and_overflow_rows_keep_their_localized_text() {
        fn compare_rows(actual: &[ui_kit::Item], expected: &[ui_kit::Item], panel: &str) {
            assert_eq!(actual.len(), expected.len(), "{panel}");
            for (row, old) in actual.iter().zip(expected) {
                assert_eq!((&row.label, &row.tip), (&old.label, &old.tip), "{panel} {}", old.id);
                compare_rows(&row.children, &old.children, panel);
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        h.app.preferences.hidden_toolbar_tabs.clear();
        h.app.preferences.ribbon_menus_skip_pinned = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let frame = h.app.ui_runtime.describe_matching(&h.app, |m| m.as_str() == "catalog");
        crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
            for tab in builtin_ribbon_tabs(&h.app) {
                let panels = RibbonPanels::new(&h.app, ui, tab, tab_sections(&frame.modules[0].root, tab), ui.painter());
                for (p, (_, commands, pins)) in panels.panels.iter().zip(ribbon_panels(&h.app, tab)) {
                    for b in p.large.iter().chain(&p.gallery) {
                        let info = crate::render_workspace::interactive_command_info(&h.app, b.selected);
                        assert_eq!(b.name, h.app.tr_command(b.selected.id, info.label), "tooltip for {}", b.selected.id);
                    }
                    for b in &p.large {
                        let info = crate::render_workspace::interactive_command_info(&h.app, b.selected);
                        assert_eq!(b.label, h.app.tr_command(b.selected.id, button_label(b.selected, info.label)));
                        if let Some(f) = b.family {
                            assert_eq!(b.split_title, h.app.tr_label(crate::workspace::ribbon_family_label(f)));
                        }
                    }
                    let expanded = panel_menu_commands(&h.app, &commands, &pins, &[], true);
                    compare_rows(&p.menu_items(&h.app, tab, true, &[]), &command_menu_items(&h.app, tab, p.panel, &expanded), &p.key);
                }
            }
        });
    }

    #[test]
    fn ribbon_lays_out_each_catalog_sections_actions_in_order() {
        fn menu_ids(items: &[ui_kit::Item], ids: &mut Vec<String>) {
            for item in items {
                if let Some(id) = item.params.as_ref().and_then(|p| p.get("catalog")).and_then(Value::as_str) {
                    ids.push(id.into());
                }
                menu_ids(&item.children, ids);
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.hidden_toolbar_tabs.clear();
        h.app.preferences.sketch_tab_always = true;
        for drawing in [false, true] {
            if drawing {
                crate::workspace::enter(&mut h.app, "drawing").unwrap();
            }
            let frame = h.app.ui_runtime.describe_matching(&h.app, |m| m.as_str() == "catalog");
            let root = &frame.modules[0].root;
            crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
                for tab in builtin_ribbon_tabs(&h.app) {
                    let sections = tab_sections(root, tab);
                    assert!(!sections.is_empty(), "{tab}");
                    let panels = RibbonPanels::new(&h.app, ui, tab, sections, ui.painter());
                    assert_eq!(panels.panels.len(), sections.len(), "{tab}");
                    for (panel, section) in panels.panels.iter().zip(sections) {
                        let mut actual = Vec::new();
                        for button in panel.large.iter().chain(&panel.gallery) {
                            actual.push(button.node.id.to_string());
                            if let Some(split) = button.split {
                                actual.extend(children(split).iter().filter(|n| n.id != button.node.id).map(|n| n.id.to_string()));
                            }
                        }
                        menu_ids(&panel.menu_items(&h.app, tab, false, &[]), &mut actual);
                        let expected: Vec<_> = children(section)
                            .iter()
                            .filter(|s| matches!(s.kind, NodeKind::ActionSet { .. }))
                            .flat_map(children)
                            // Menu subfamilies open using the shared menu's own submenu widget.
                            .filter(|n| command_action(n).is_some() || n.hints.priority != Some(Priority::Overflow))
                            .map(|n| n.id.to_string())
                            .collect();
                        assert_eq!(actual, expected, "{}", section.id);
                    }
                }
            });
        }
    }

    /// A ribbon button is sized from the label it draws: a command's own translation, not
    /// another entry's with the same English text. In Spanish the Ground button is measured
    /// as "Fijar", the text it shows; a sketch family's button keeps its family label's
    /// width, whichever of its commands it shows.
    #[test]
    fn a_ribbon_button_is_sized_from_the_label_it_draws() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"language": "es"}));
        let ground = solidcraft_engine_app::find_command("occurrence.ground").unwrap();
        assert_eq!(ribbon_size_label(&h.app, ground, None), "Fijar");
        assert_eq!(ribbon_size_label(&h.app, ground, None), h.app.tr_command(ground.id, crate::workspace::ribbon_button_label(ground)));
        let family = crate::sketch_families::family("sketch.construction_line").unwrap();
        let first = solidcraft_engine_app::find_command(family.commands.first().unwrap()).unwrap();
        assert_eq!(ribbon_size_label(&h.app, first, Some(family)), h.app.tr_label(crate::workspace::ribbon_family_label(family)));
    }

    /// A ribbon button's tooltip names the command as the button does: in Spanish Ground's
    /// reads "Fijar", and Export's "Exportar", each the command's own entry.
    #[test]
    fn a_ribbon_tooltip_names_its_command_as_its_button_does() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"language": "es"}));
        for (id, name) in [("occurrence.ground", "Fijar"), ("file.export", "Exportar")] {
            let command = solidcraft_engine_app::find_command(id).unwrap();
            assert_eq!(ribbon_command_name(&h.app, command), name, "{id}");
            assert_eq!(ribbon_command_name(&h.app, command), ribbon_size_label(&h.app, command, None), "{id}");
        }
    }

    #[test]
    fn translated_workspace_captions_fit_with_room_for_the_arrow() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for layout in ["floating", "compact"] {
            h.call("ui.set", json!({"layout": layout}));
            for labels in [true, false] {
                h.app.preferences.ribbon_labels = labels;
                for language in ["en", "ru", "de", "ja", "ko", "uk"] {
                    h.call("ui.prefs", json!({"language": language}));
                    h.frames(3);
                    let ws = crate::scenario::rect_of("workspace_switcher").unwrap();
                    let caption = tr!(h.app, "ui.ribbon_workspace");
                    let text = h
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == caption => Some(text),
                            _ => None,
                        })
                        .unwrap();
                    let bounds = Rect::from_min_size(text.pos, text.galley.size());
                    assert!(bounds.left() >= ws.left() + 4.0, "{language}, {layout}, labels={labels}: {bounds:?} outside {ws:?}");
                    assert!(bounds.right() + 12.0 <= ws.right() - 4.0, "{language}, {layout}, labels={labels}: no room for the arrow");
                    if language == "en" {
                        assert!(!text.galley.elided, "the English caption still fits whole");
                    }
                }
            }
        }
    }

    fn tab_test_themes() -> Vec<Tokens> {
        crate::test_support::host_data();
        let mut themes = Vec::new();
        for dark in [false, true] {
            for vision in solidcraft_theme::ColorVision::ALL {
                themes.push(Tokens::themed(dark, vision));
            }
        }
        themes.extend(crate::theme_files::builtin().iter().map(crate::theme_files::resolve));
        themes
    }

    #[test]
    fn a_selected_contextual_tab_stands_out_and_an_unselected_one_is_outlined() {
        for t in tab_test_themes() {
            for tab in ["SKETCH", "SHEET METAL"] {
                let accent = crate::workspace::tab_accent(&t, tab);
                for hovered in [false, true] {
                    let active = ribbon::tab_style(&t, crate::workspace::tab_accent(&t, tab), true, true, hovered);
                    let inactive = ribbon::tab_style(&t, crate::workspace::tab_accent(&t, tab), true, false, hovered);
                    let (fill, ink) = accent.pill(&t);
                    assert_eq!(active, ribbon::TabStyle { fill, ink, outline: Color32::TRANSPARENT });
                    assert_eq!(
                        inactive,
                        ribbon::TabStyle {
                            outline: accent.color,
                            ..ribbon::tab_style(&t, crate::workspace::tab_accent(&t, tab), false, false, hovered)
                        }
                    );
                    assert!(solidcraft_theme::contrast_ratio(active.ink, active.fill) >= 4.5, "{tab}: selected text must remain readable");
                    // The selected contextual tab is the solid pill; the unselected one never is.
                    assert!(
                        solidcraft_theme::contrast_ratio(active.fill, t.toolbar)
                            > solidcraft_theme::contrast_ratio(if hovered { t.hover } else { t.toolbar }, t.toolbar),
                        "{tab}: the selected tab must be the more prominent one"
                    );
                }
            }
        }
    }

    #[test]
    fn ordinary_tabs_keep_their_selected_hovered_and_idle_colors() {
        for t in tab_test_themes() {
            for tab in ["MODEL", "SURFACE", "SHEET METAL"] {
                let accent = crate::workspace::tab_accent(&t, tab);
                for hovered in [false, true] {
                    let none = Color32::TRANSPARENT;
                    assert_eq!(
                        ribbon::tab_style(&t, crate::workspace::tab_accent(&t, tab), false, true, hovered),
                        ribbon::TabStyle { fill: accent.soft, ink: accent.ink, outline: none }
                    );
                    let idle = if hovered { t.hover } else { none };
                    assert_eq!(
                        ribbon::tab_style(&t, crate::workspace::tab_accent(&t, tab), false, false, hovered),
                        ribbon::TabStyle { fill: idle, ink: t.text, outline: none }
                    );
                }
            }
        }
    }

    #[test]
    fn ribbon_weight_is_painted_once_at_a_pixel_aligned_origin() {
        for scale in [1.0, 1.5, 2.0] {
            let ctx = crate::fonts::test_context();
            ctx.set_pixels_per_point(scale);
            let ink = Tokens::get().text_dim;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ribbon::text(ui, pos2(100.3, 40.7), "Selected tab", 13.0, ink, true);
            });
            output.textures_delta.clear();
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Selected tab" => Some(text),
                    _ => None,
                })
                .collect();
            assert_eq!(text.len(), 1, "ribbon labels must never be drawn twice");
            let text = text[0];
            assert_eq!(text.galley.job.sections[0].format.font_id, crate::ui_kit::type_face::semibold(13.0));
            assert_eq!(text.galley.job.sections[0].format.color, ink);
            assert!((text.pos.x * scale - (text.pos.x * scale).round()).abs() < 0.001);
            assert!((text.pos.y * scale - (text.pos.y * scale).round()).abs() < 0.001);
        }
    }

    /// Every promoted button's label, in every language, sits between the button's icon and its
    /// bottom edge, so the hover highlight holds all of it (#8391). One line stays where it was.
    #[test]
    fn every_promoted_label_fits_in_its_button_below_the_icon() {
        let ctx = crate::fonts::test_context();
        let mut two_lines = 0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let specs = solidcraft_engine_app::command_specs();
            for section in crate::workspace::SECTIONS {
                let (commands, count) = crate::workspace::layout(section.tab, section.panel, &specs).unwrap();
                for command in commands.iter().take(count) {
                    for catalog in crate::i18n::LOCALES {
                        let locale = solidcraft_ui_text::Locale::for_language(catalog.id);
                        let label = locale.label(crate::workspace::ribbon_button_label(command));
                        let whole = Rect::from_min_size(pos2(40.0, 2.0), vec2(ribbon::button_width(&painter, label), ribbon::BUTTON_HEIGHT));
                        let galley = ribbon::button_galley(&painter, label, whole.width() - ribbon::BUTTON_LABEL_PADDING, Color32::WHITE);
                        let top = ribbon::label_top(whole, galley.size().y);
                        let at = format!("{} in {}: {label:?}", command.id, catalog.id);
                        // The icon is 26 points square, centred 16 points below the button's top.
                        assert!(top >= whole.top() + 16.0 + 13.0, "{at} starts at {top} over the icon");
                        assert!(top + galley.size().y <= whole.bottom() - ribbon::BUTTON_LABEL_BOTTOM + 0.01, "{at} runs past the button");
                        if galley.rows.len() == 1 {
                            assert_eq!(top, whole.top() + ribbon::BUTTON_LABEL_TOP, "{at}");
                        } else {
                            two_lines += 1;
                        }
                    }
                }
            }
        });
        output.textures_delta.clear();
        assert!(two_lines > 0, "some labels take two lines");
    }

    /// #9083: a one-word label too wide for `BUTTON_MAX_WIDTH` ("Interferen…" on the Inspect
    /// ribbon, "Schnittan…" on the German Drawing ribbon) shows whole on a button up to
    /// `BUTTON_WORD_MAX_WIDTH` wide. A label with a space still wraps at `BUTTON_MAX_WIDTH`, so
    /// the ribbon grows only for the buttons that were cut.
    #[test]
    fn a_long_one_word_label_shows_whole_on_a_wider_button() {
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let whole = |label: &str| {
                let width = ribbon::button_width(&painter, label);
                assert!(width <= ribbon::BUTTON_WORD_MAX_WIDTH, "{label}: {width}");
                assert_eq!(
                    ribbon::button_lines(&painter, label, width - ribbon::BUTTON_LABEL_PADDING),
                    vec![label],
                    "{label} shows whole at {width}"
                );
            };
            for id in ["inspect.interference", "sketch.constraint.perpendicular"] {
                let label = crate::workspace::ribbon_button_label(solidcraft_engine_app::find_command(id).unwrap());
                assert!(
                    ribbon::label_width(&painter, label) + ribbon::BUTTON_LABEL_PADDING > ribbon::BUTTON_MAX_WIDTH,
                    "{id}: {label} needs more than the wrap width"
                );
                whole(label);
            }
            for label in ["Schnittansicht", "Basisansicht"] {
                whole(label);
            }
            // Every promoted label in every language: wider than BUTTON_MAX_WIDTH only when it is
            // one word on one line, and then shown whole when it fits BUTTON_WORD_MAX_WIDTH.
            let specs = solidcraft_engine_app::command_specs();
            let mut grown = 0;
            for section in crate::workspace::SECTIONS {
                let (commands, count) = crate::workspace::layout(section.tab, section.panel, &specs).unwrap();
                for command in commands.iter().take(count) {
                    for catalog in crate::i18n::LOCALES {
                        let label = solidcraft_ui_text::Locale::for_language(catalog.id).label(crate::workspace::ribbon_button_label(command));
                        let width = ribbon::button_width(&painter, label);
                        if width <= ribbon::BUTTON_MAX_WIDTH {
                            continue;
                        }
                        grown += 1;
                        let at = format!("{} in {}: {label:?} at {width}", command.id, catalog.id);
                        assert!(!label.trim().chars().any(|c| c.is_whitespace() || c == '/'), "{at} has a space to wrap at");
                        let lines = ribbon::button_lines(&painter, label, width - ribbon::BUTTON_LABEL_PADDING);
                        assert_eq!(lines.len(), 1, "{at}");
                        if ribbon::label_width(&painter, label) + ribbon::BUTTON_LABEL_PADDING <= ribbon::BUTTON_WORD_MAX_WIDTH {
                            assert_eq!(lines, vec![label], "{at}");
                        }
                    }
                }
            }
            assert!(grown > 0, "some one-word labels need the wider button");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn every_promoted_label_wraps_only_at_word_boundaries() {
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let specs = solidcraft_engine_app::command_specs();
            for section in crate::workspace::SECTIONS {
                let (commands, count) = crate::workspace::layout(section.tab, section.panel, &specs).unwrap();
                for command in commands.iter().take(count) {
                    for catalog in crate::i18n::LOCALES {
                        let locale = solidcraft_ui_text::Locale::for_language(catalog.id);
                        let label = locale.label(crate::workspace::ribbon_button_label(command));
                        let width = ribbon::button_width(&painter, label) - ribbon::BUTTON_LABEL_PADDING;
                        let galley = ribbon::button_galley(&painter, label, width, Color32::WHITE);
                        assert!(galley.rows.len() <= 2, "{}: {label}", command.id);
                        assert!(galley.size().x <= width + 0.01, "{}: {label}: {} > {width}", command.id, galley.size().x);
                        if solidcraft_ui_text::bidi::has_rtl(label) {
                            // epaint adds zero-width glyphs to right-to-left rows, so their text
                            // is not the source text: check the lines the galley is built from.
                            let lines = ribbon::button_lines(&painter, label, width);
                            let first = lines[0].strip_prefix('…').unwrap_or(&lines[0]);
                            assert!(label.ends_with(first), "{}: {label} -> {lines:?}", command.id);
                            if let [first, second] = lines.as_slice()
                                && !first.starts_with('…')
                                && !second.starts_with('…')
                            {
                                // Both lines whole: they split the label at a space or after a slash.
                                assert!(
                                    *label == format!("{second} {first}") || *label == format!("{second}{first}"),
                                    "{}: {label} -> {lines:?}",
                                    command.id
                                );
                            }
                            continue;
                        }
                        let first = galley.rows.first().unwrap().text();
                        let visible = first.strip_suffix('…').unwrap_or(&first);
                        assert!(label.starts_with(visible), "{}: {label} -> {first}", command.id);
                        if let Some(second) = galley.rows.get(1) {
                            let second = second.text();
                            let next = second.strip_suffix('…').unwrap_or(&second);
                            // The second line must start at a legal source boundary,
                            // including when the first line was ellipsized.
                            assert!(
                                label.char_indices().any(|(at, ch)| {
                                    let end = at + ch.len_utf8();
                                    (ch.is_whitespace() || ch == '/' || ribbon::cjk_word_break(label, end))
                                        && label[end..].trim_start().starts_with(next)
                                        && (first.ends_with('…') || label[..end].trim() == first)
                                }),
                                "{}: {label} -> {first:?}, {second:?} breaks inside a word",
                                command.id
                            );
                        }
                    }
                }
            }
            for label in ["Rectangular", "Dimension", "Coincident", "Chamfer", "Revolve"] {
                let width = ribbon::button_width(&painter, label);
                assert_eq!(ribbon::button_lines(&painter, label, width - ribbon::BUTTON_LABEL_PADDING), vec![label]);
                assert!((BUTTON_MIN_WIDTH..=ribbon::BUTTON_MAX_WIDTH).contains(&width));
            }
            let finish = solidcraft_engine_app::find_command("sketch.finish").unwrap();
            let label = crate::workspace::ribbon_button_label(finish);
            let width = ribbon::button_width(&painter, label);
            assert_eq!(ribbon::button_lines(&painter, label, width - ribbon::BUTTON_LABEL_PADDING), vec!["Finish", "Sketch"]);
            // Exercise full labels and pinned commands too, not just compact defaults.
            for (label, width, expected) in [
                ("Coincident", 50.0, vec!["Coincident"]),
                ("Rectangular Pattern", 50.0, vec!["Rectangular", "Pattern"]),
                ("Move/Copy", 40.0, vec!["Move/", "Copy"]),
            ] {
                let lines = ribbon::button_lines(&painter, label, width);
                // Exact glyph widths depend on the bundled font: verify the source
                // word stays on its own line, with only an optional suffix omitted.
                assert_eq!(lines.len(), expected.len(), "{label}: {lines:?}");
                for (actual, word) in lines.iter().zip(expected) {
                    assert!(actual == word || actual.strip_suffix('…').is_some_and(|prefix| word.starts_with(prefix)), "{label}: {lines:?}");
                }
            }
            let lines = ribbon::button_lines(&painter, "one two three four five", 50.0);
            assert_eq!(lines.len(), 2);
            assert!(lines[1].ends_with('…'));
            let lines = ribbon::button_lines(&painter, "長い日本語のラベル 続き", 50.0);
            assert_eq!(lines.len(), 2);
            assert!(lines[0].ends_with('…'));
            // Hebrew comes in display order (`solidcraft_ui_text::bidi::visual`): the reader starts at the right end,
            // so "סקיצה חדשה" (New Sketch, stored as "חדשה סקיצה") puts סקיצה on the first line.
            let label = solidcraft_ui_text::bidi::visual("סקיצה חדשה").into_owned();
            let width = ribbon::label_width(&painter, "סקיצה").max(ribbon::label_width(&painter, "חדשה")) + 1.0;
            assert!(ribbon::label_width(&painter, &label) > width);
            assert_eq!(ribbon::button_lines(&painter, &label, width), vec!["סקיצה", "חדשה"]);
            let lines = ribbon::button_lines(&painter, &solidcraft_ui_text::bidi::visual("אחת שתיים שלוש ארבע חמש"), 50.0);
            assert_eq!(lines.len(), 2);
            assert!(lines[1].starts_with('…'), "{lines:?}");
        });
        output.textures_delta.clear();
        // Japanese is measured with the bundled Japanese face, as a Japanese UI draws it: without it
        // the glyphs are missing and their width says nothing.
        let ctx = crate::fonts::test_context();
        let cjk = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf"));
        assert!(crate::fonts::install_cjk_font_for(&ctx, cjk.to_vec(), "ja"));
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let ja = solidcraft_ui_text::Locale::for_language("ja");
            for (id, expected) in [
                ("sketch.create", vec!["新規", "スケッチ"]),
                ("config.table", vec!["構成", "テーブル"]),
                ("construct.plane.offset", vec!["オフセット", "平面"]),
                ("surface.loft", vec!["ロフト"]),
                ("mesh.convert", vec!["メッシュを", "変換"]),
                ("component.create", vec!["新規", "コンポ"]),
                ("joint.origin", vec!["ジョイント", "原点"]),
                ("joint.drive", vec!["ジョイントを", "駆動"]),
            ] {
                let command = solidcraft_engine_app::find_command(id).unwrap();
                let label = ja.label(crate::workspace::ribbon_button_label(command));
                let width = ribbon::button_width(&painter, label) - ribbon::BUTTON_LABEL_PADDING;
                assert_eq!(ribbon::button_lines(&painter, label, width), expected, "{id}");
            }
            let comp = solidcraft_engine_app::find_command("component.create").unwrap();
            assert_eq!(ja.label(comp.label), "新規コンポーネント");
        });
        output.textures_delta.clear();
    }

    /// #22947: in a Chinese interface the ribbon's tab labels read centred in their tabs. A Chinese
    /// face leads the row with a metrics box taller than its glyphs, so centring that box alone
    /// leaves the glyphs high.
    #[test]
    fn chinese_ribbon_tab_labels_read_centred_in_their_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "zh".into();
        h.app.home.open = false;
        crate::fonts::setup_fonts_for(&h.ctx, "zh", &h.app.preferences.ui_font);
        h.frames(3);
        for tab in crate::workspace::TABS {
            let tab_rect = crate::scenario::rect_of(&format!("toolbar_tab:{tab}")).unwrap_or_else(|| panic!("{tab} is drawn"));
            let label = h
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(text) if tab_rect.contains(text.pos + text.galley.size() / 2.0) => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{tab}'s label"));
            // A capital in the label's font, laid out alone: where its ink sits in a row.
            let font = label.galley.job.sections[0].format.font_id.clone();
            let job = egui::text::LayoutJob::single_section("H".to_owned(), egui::TextFormat::simple(font, Color32::WHITE));
            let probe = h.ctx.fonts_mut(|fonts| fonts.layout_job(job));
            let ink = label.pos.y + probe.mesh_bounds.center().y;
            assert!((ink - tab_rect.center().y).abs() <= 0.5, "{tab}: the label's ink at {ink}, the tab's middle at {}", tab_rect.center().y);
        }
    }
}

#[cfg(test)]
mod ribbon_gallery_tests {
    use super::*;
    use crate::scenario::{Harness, rect_of};

    /// Press `at`, move the pointer `by` in a few frames and let go there.
    fn press_move_release(h: &mut Harness, at: egui::Pos2, by: egui::Vec2) {
        let button = egui::PointerButton::Primary;
        h.app.synthetic.push(egui::Event::PointerMoved(at));
        h.app.synthetic.push(egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: Default::default() });
        h.app.synthetic.extend((1..=4).map(|k| egui::Event::PointerMoved(at + by * (k as f32 / 4.0))));
        h.app.synthetic.push(egui::Event::PointerButton { pos: at + by, button, pressed: false, modifiers: Default::default() });
        while !h.app.synthetic.is_empty() {
            h.frame();
        }
        h.frames(2);
    }

    /// A press on a ribbon button that moves a few points before it is let go still runs the
    /// command: egui alone takes a press moved past its click distance for a drag and runs nothing.
    /// One that moves past `REORDER_START` drags the button instead and runs nothing.
    #[test]
    fn a_press_that_moves_a_little_still_runs_its_button() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let line = rect_of("button:sketch.line").expect("the Line button");
        h.app.tool = None;
        press_move_release(&mut h, line.center(), egui::vec2(8.0, 0.0));
        assert!(h.app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"), "the 8-point press ran Line: {:?}", h.app.tool.as_ref().map(|t| t.cmd));
        assert_eq!(rect_of("button:sketch.line"), Some(line), "and moved nothing");
        h.app.tool = None;
        h.frames(2);
        press_move_release(&mut h, line.center(), egui::vec2(0.0, 300.0));
        assert!(h.app.tool.is_none(), "a long drag runs nothing");
        crate::toolbar_custom::reset(&mut h.app, "SKETCH");
        h.frames(2);
    }

    #[test]
    fn dragged_constraint_becomes_full_button_and_reset_restores_gallery() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let id = crate::workspace::CONSTRAINT_GALLERY[0];
        let cell_handle = format!("ribbon:constraint:{id}");
        let button_handle = format!("toolbar:{id}");
        let button = format!("button:{id}");
        let cell = rect_of(&cell_handle).unwrap();
        let count = || crate::scenario::handles("ribbon:constraint:").len();
        let original_count = count();
        h.step(&json!({"drag":[{"handle":button_handle},{"handle":"toolbar:sketch.dimension"}]})).unwrap();
        h.frames(3);
        assert!(rect_of(&cell_handle).is_none());
        let full = rect_of(&button).unwrap();
        assert!(full.height() > cell.height());
        assert!(full.left() < rect_of("button:sketch.dimension").unwrap().left());
        assert_eq!(count(), original_count - 1);
        let next = format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[1]);
        assert_eq!(rect_of(&next).unwrap().top(), cell.top());
        h.step(&json!({"drag":[{"handle":button_handle},{"handle":next}]})).unwrap();
        h.frames(3);
        assert_eq!(rect_of(&cell_handle), Some(cell));
        assert_eq!(count(), original_count);
        h.step(&json!({"drag":[{"handle":button_handle},{"handle":"toolbar:sketch.dimension"}]})).unwrap();
        h.frames(3);
        assert!(rect_of(&cell_handle).is_none());
        let saved = crate::toolbar_custom::export(&h.app);
        crate::toolbar_custom::reset(&mut h.app, "SKETCH");
        crate::toolbar_custom::import(&mut h.app, &saved).unwrap();
        h.frames(3);
        assert!(rect_of(&cell_handle).is_none());
        assert_eq!(rect_of(&button).unwrap().height(), full.height());
        // Settings saved before the gallery could change load with the default gallery.
        let mut older = h.app.toolbar_custom.prefs();
        older.as_object_mut().unwrap().remove("small");
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&older);
        assert_eq!(loaded.panels, h.app.toolbar_custom.panels);
        assert!(loaded.is_small("SKETCH", "CONSTRAIN", id, false, true));
        // Settings saved when only the constraint gallery could change keep its large buttons.
        older["gallery_buttons"] = json!({"DESIGN/SKETCH": [id]});
        loaded.load(&older);
        assert!(!loaded.is_small("SKETCH", "CONSTRAIN", id, false, true));
        assert_eq!(loaded.small, h.app.toolbar_custom.small);
        crate::toolbar_custom::reset(&mut h.app, "MODEL");
        h.frames(2);
        assert!(rect_of(&cell_handle).is_none());
        crate::toolbar_custom::reset(&mut h.app, "SKETCH");
        h.frames(3);
        assert_eq!(rect_of(&cell_handle), Some(cell));
        assert_eq!(count(), original_count);
    }

    /// #6165: the small-icon ribbon adds galleries of small icons to the sketch panels; the
    /// standard ribbon stays as it was.
    #[test]
    fn the_small_icon_ribbon_adds_galleries_and_the_standard_one_stays_as_it_was() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let cell = vec2(24.0, 20.0);
        // Standard: the large buttons and the constraint gallery people know, nothing else.
        assert!(rect_of("button:sketch.ellipse").is_none());
        assert!(rect_of("button:sketch.constraint.concentric").is_none());
        let trim = rect_of("button:sketch.trim").map(|r| r.height());
        assert!(trim.is_some_and(|h| h > cell.y));
        h.app.preferences.ribbon_small_icons = true;
        h.frames(3);
        for id in ["sketch.ellipse", "sketch.extend", "sketch.constraint.concentric", "sketch.intersect"] {
            assert_eq!(rect_of(&format!("button:{id}")).map(|r| r.size()), Some(cell), "{id}");
        }
        assert_eq!(rect_of("button:sketch.trim").map(|r| r.height()), trim);
        // Filled column by column: the second cell is under the first.
        let [a, b] = ["sketch.constraint.horizontal_vertical", "sketch.constraint.coincident"].map(|id| rect_of(&format!("button:{id}")).unwrap());
        assert!((a.left() - b.left()).abs() < 0.5 && b.top() > a.bottom());
        // Every command of a gallery is pinned, so its menu offers Show Large.
        assert!(crate::toolbar_custom::pinned_on(&h.app, "SKETCH", "sketch.ellipse").is_some());
    }

    /// #6165: any button switches between large and small from its menu; the choice is kept with
    /// the preferences, and Reset Toolbar restores the default sizes.
    #[test]
    fn a_button_switches_between_large_and_small_and_reset_restores_it() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let cell = vec2(24.0, 20.0);
        assert_eq!(rect_of("button:sketch.constraint.equal").map(|r| r.size()), Some(cell));
        let items = crate::toolbar_custom::command_items(&h.app, "sketch.constraint.equal");
        let size = items.iter().find(|i| i.id == "ui.toolbarSize").and_then(|i| i.params.clone());
        assert_eq!(size, Some(json!({"command": "sketch.constraint.equal", "small": false})));
        crate::toolbar_custom::run(&mut h.app, "ui.toolbarSize", &json!({"command": "sketch.constraint.equal", "small": false}));
        h.frames(2);
        assert!(rect_of("ribbon:constraint:sketch.constraint.equal").is_none());
        assert!(rect_of("button:sketch.constraint.equal").is_some_and(|r| r.height() > cell.y));
        // A large button made small joins the gallery after its fixed cells.
        crate::toolbar_custom::set_small(&mut h.app, "SKETCH", "sketch.dimension", true);
        h.frames(2);
        assert_eq!(rect_of("button:sketch.dimension").map(|r| r.size()), Some(cell));
        // Kept with the preferences.
        let mut loaded = crate::toolbar_custom::ToolbarCustom::default();
        loaded.load(&h.app.toolbar_custom.prefs());
        assert_eq!(loaded, h.app.toolbar_custom);
        crate::toolbar_custom::reset(&mut h.app, "SKETCH");
        h.frames(2);
        assert_eq!(rect_of("button:sketch.constraint.equal").map(|r| r.size()), Some(cell));
        assert!(h.app.toolbar_custom.small.is_empty());
    }

    #[test]
    fn constraint_gallery_preserves_button_handles_order_and_pin_actions() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let dimension = rect_of("button:sketch.dimension").unwrap();
        let mut cells = Vec::new();
        for id in crate::workspace::CONSTRAINT_GALLERY {
            let cell = rect_of(&format!("ribbon:constraint:{id}")).unwrap();
            assert_eq!(cell.size(), vec2(24.0, 20.0));
            assert_eq!(rect_of(&format!("button:{id}")), Some(cell));
            assert!(cell.left() > dimension.right());
            cells.push(cell);
        }
        for row in cells.chunks(3) {
            assert!(row.windows(2).all(|pair| pair[0].right() < pair[1].left() && pair[0].top() == pair[1].top()));
        }
        for col in 0..3 {
            assert_eq!(cells[col].left(), cells[col + 3].left());
            assert!(cells[col].bottom() < cells[col + 3].top());
        }
        h.step(&json!({"click":{"handle":"ribbon:constraint:sketch.constraint.equal"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.constraint.equal"));
        h.step(&json!({"key":"Escape"})).unwrap();
        crate::toolbar_custom::remove(&mut h.app, "SKETCH", "sketch.constraint.equal");
        h.frames(2);
        assert!(rect_of("ribbon:constraint:sketch.constraint.equal").is_none());
        crate::toolbar_custom::pin(&mut h.app, "SKETCH", "sketch.constraint.equal").unwrap();
        h.frames(2);
        assert!(rect_of("ribbon:constraint:sketch.constraint.equal").is_some());
    }

    /// Constraints the user pins join the small-cell grid after the default six, in pin order,
    /// and the grid grows a column; the preference off keeps them full-size buttons.
    #[test]
    fn pinned_constraints_are_small_grid_cells() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let first = rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[0])).unwrap();
        let last = rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[5])).unwrap();
        for id in ["sketch.constraint.midpoint", "sketch.constraint.fix"] {
            crate::toolbar_custom::pin(&mut h.app, "SKETCH", id).unwrap();
        }
        h.frames(3);
        let midpoint = rect_of("ribbon:constraint:sketch.constraint.midpoint").unwrap();
        let fix = rect_of("ribbon:constraint:sketch.constraint.fix").unwrap();
        assert_eq!(midpoint.size(), first.size());
        // Eight cells in two rows of four: the defaults keep their places, the pins fill column four.
        assert_eq!(rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[0])), Some(first));
        assert_eq!(
            (midpoint.top(), midpoint.left() - 27.0),
            (first.top(), rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[2])).unwrap().left())
        );
        assert_eq!((fix.top(), fix.left()), (last.top(), midpoint.left()));
        h.step(&json!({"click":{"handle":"ribbon:constraint:sketch.constraint.midpoint"}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.constraint.midpoint"));
        h.step(&json!({"key":"Escape"})).unwrap();
        // Dimension is not a constraint cell, and the old full-size buttons are a preference away.
        assert!(rect_of("ribbon:constraint:sketch.dimension").is_none());
        h.app.preferences.pinned_constraints_in_grid = false;
        h.frames(3);
        assert!(rect_of("ribbon:constraint:sketch.constraint.midpoint").is_none());
        assert!(rect_of("button:sketch.constraint.midpoint").unwrap().height() > first.height());
        assert_eq!(rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[5])).map(|r| r.size()), Some(last.size()));
    }

    #[test]
    fn re_pinned_concentric_returns_to_the_small_constraint_grid() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1800,"height":900}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(3);
        let id = "sketch.constraint.concentric";
        let cell = format!("ribbon:constraint:{id}");
        crate::toolbar_custom::pin(&mut h.app, "SKETCH", id).unwrap();
        h.frames(3);
        let first = rect_of(&format!("ribbon:constraint:{}", crate::workspace::CONSTRAINT_GALLERY[0])).unwrap();
        let small = rect_of(&cell).unwrap();
        assert_eq!(small.size(), first.size());

        // Drag it out to a full-size button, remove it, then pin it again.
        crate::toolbar_custom::reorder(&mut h.app, "SKETCH", id, "CONSTRAIN", None);
        h.frames(3);
        assert!(rect_of(&cell).is_none());
        assert!(rect_of(&format!("button:{id}")).unwrap().height() > small.height());
        crate::toolbar_custom::remove(&mut h.app, "SKETCH", id);
        crate::toolbar_custom::pin(&mut h.app, "SKETCH", id).unwrap();
        h.frames(3);
        assert_eq!(rect_of(&cell).map(|r| r.size()), Some(first.size()));
    }
}

#[cfg(test)]
mod fill_width_tests {
    use super::*;

    /// #2108: at every common window width, in the Solid and the Sketch tab, the toolbar uses the
    /// width it has. No blank run wider than one button while something is hidden, every panel
    /// on the toolbar shows its icons, the » menu only when even one button a panel won't fit,
    /// and neither the tab row nor the title bar's own controls run into each other.
    #[test]
    fn pop_out_ribbon_overlays_without_changing_view_bounds() {
        for layout in [crate::ui_kit::LayoutMode::Docked, crate::ui_kit::LayoutMode::Floating] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.ui.layout = layout;
            h.app.shell.cards.clear();
            let rect = Rect::from_min_size(pos2(0.0, 42.0), vec2(900.0, 650.0));
            let expected = crate::shell::panel_bounds(&h.app, rect);
            for fraction in [0.0, 0.2, 1.0, 0.0] {
                h.ctx
                    .run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_max(egui::Pos2::ZERO, rect.max)), ..Default::default() }, |ui| {
                        pop_out_ribbon(&mut h.app, ui, rect, fraction, false, None);
                        assert_eq!(crate::shell::panel_bounds(&h.app, rect), expected);
                        assert_eq!(h.app.shell.ribbon_overlay.is_some(), fraction > 0.0);
                        if let Some(overlay) = h.app.shell.ribbon_overlay {
                            assert!(overlay.top() >= rect.top());
                            assert!(crate::shell::covered(&h.app, overlay.center()));
                            if fraction == 1.0 {
                                let gap = Container::for_layout(layout, Surface::Chrome).gap();
                                assert_eq!(overlay.top(), rect.top() + gap);
                                assert_eq!(overlay.left(), rect.left() + gap);
                                assert_eq!(overlay.right(), rect.right() - gap);
                            }
                        }
                    })
                    .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn pop_out_render_stage_bar_follows_layout_without_reserving_view_bounds() {
        use crate::ui_kit::LayoutMode;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::workspace::enter(&mut h.app, "render").unwrap();
        h.app.shell.cards.clear();
        let view = Rect::from_min_size(pos2(0.0, 42.0), vec2(900.0, 650.0));
        let screen = Rect::from_min_max(egui::Pos2::ZERO, view.max);
        for (layout, gap) in [(LayoutMode::Docked, 0.0), (LayoutMode::Floating, 8.0)] {
            h.app.ui.layout = layout;
            for labels in [false, true] {
                h.app.preferences.ribbon_labels = labels;
                crate::scenario::clear_handles();
                h.ctx
                    .run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                        pop_out_ribbon(&mut h.app, ui, view, 1.0, false, None);
                    })
                    .drop_without_applying_deltas();
                let switcher = crate::scenario::rect_of("workspace_switcher").unwrap();
                let bar = crate::scenario::rect_of("render:stage_bar").unwrap();
                assert_eq!(switcher.size(), vec2(104.0, 88.0));
                assert_eq!(switcher.min, view.min + vec2(gap, gap));
                assert_eq!(bar.top(), switcher.top());
                assert_eq!(bar.height(), switcher.height());
                assert_eq!(bar.left(), switcher.right() + gap);
                assert_eq!(bar.right(), view.right() - gap);
                assert_eq!(h.app.shell.ribbon_overlay, Some(switcher.union(bar)));
                assert!(crate::shell::covered(&h.app, bar.center()));
                assert_eq!(crate::shell::panel_bounds(&h.app, view), view);
            }
        }
    }

    #[test]
    fn toolbar_fills_its_width_from_wide_to_narrow_windows() {
        // Either header layout: the ribbon fits the same way with search in the bar.
        for (sketch, layout) in [false, true].into_iter().flat_map(|s| [(s, HeaderLayout::DESKTOP), (s, HeaderLayout::COMPACT)]) {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.custom_titlebar = true;
            h.app.header = layout;
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            if sketch {
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            }
            let tab = if sketch { "SKETCH" } else { "MODEL" };
            h.app.ui.tab = tab.into();
            for w in [1920.0, 1600.0, 1440.0, 1366.0, 1280.0, 1100.0, 900.0, 700.0] {
                h.call("ui.resize", json!({"width":w,"height":900}));
                h.frames(3);
                let at = format!("{tab} at {w}, {layout:?}");
                let bar = crate::scenario::rect_of("toolbar").unwrap();
                let finish = crate::scenario::rect_of("panel:SKETCH:FINISH SKETCH");
                // The room for the other panels: the bar less the Finish group kept for it.
                let right = bar.right() - 4.0 - finish.map_or(0.0, |f| f.width() + 4.0);
                let count = |name: &str| crate::scenario::count_of(name).unwrap_or(-1.0);
                let (collapsed, trimmed, more) = (count("toolbar_collapsed"), count("toolbar_trimmed"), count("toolbar_more"));
                // The exit groups with nothing to leave are not on the toolbar.
                let lists: Vec<_> =
                    crate::toolbar_custom::panel_lists(tab).into_iter().filter(|(panel, _, _)| panel_shown(&h.app, tab, panel)).collect();
                let mut end = bar.left();
                let mut on_bar = 0;
                for (panel, cmds, promote) in &lists {
                    let Some(rect) = crate::scenario::rect_of(&format!("panel:{tab}:{panel}")) else { continue };
                    on_bar += 1;
                    if !exit_panel(tab, panel) {
                        end = end.max(rect.right() + ribbon::PANEL_GAP);
                    }
                    if crate::toolbar_custom::buttons(&h.app, tab, panel, cmds, *promote).is_empty() {
                        continue;
                    }
                    let icons = crate::scenario::handles("button:").iter().filter(|(_, p)| rect.contains(*p)).count()
                        + usize::from(crate::scenario::handle_at(&format!("collapsed:{tab}:{panel}")).is_some());
                    assert!(icons >= 1, "{at}: {panel} shows no icons");
                }
                assert_eq!(on_bar + more as usize, lists.len(), "{at}: every panel is on the toolbar or in the » menu");
                let overflow = crate::scenario::rect_of("toolbar:overflow");
                assert_eq!(overflow.is_some(), more > 0.0, "{at}: the » menu shows exactly when a panel is in it");
                let gap = right - end - if more > 0.0 { ribbon::MORE_ROOM } else { 0.0 };
                assert!(gap >= -0.5, "{at}: the panels run {} px past the room", -gap);
                let hidden = collapsed + trimmed + more > 0.0;
                let button = if more > 0.0 {
                    ribbon::COLLAPSED_WIDTH + ribbon::PANEL_GAP
                } else if sketch {
                    ribbon::GALLERY_WIDTH + ribbon::BUTTON_GAP
                } else {
                    BUTTON_MIN_WIDTH + ribbon::BUTTON_GAP
                };
                if hidden {
                    assert!(gap < button, "{at}: {gap} px left blank while buttons are hidden");
                }
                // The » menu only when one button a panel can't fit.
                if w >= 900.0 {
                    assert_eq!(more, 0.0, "{at}: the » menu while there is room");
                }
                if w >= 1600.0 {
                    assert!(!hidden, "{at}: buttons hidden on a wide window");
                }
                if let Some(o) = overflow {
                    assert!(o.right() <= right + 4.0, "{at}: the » button overlaps Finish or the right edge");
                }
                if sketch {
                    let finish = finish.expect("Finish group stays visible");
                    if more > 0.0 {
                        assert_eq!(finish.right(), bar.right(), "{at}: Finish moves right of the » menu");
                    } else {
                        assert!((finish.left() - end).abs() < 0.5, "{at}: Finish follows the last panel ({} vs {end})", finish.left());
                    }
                    assert!(crate::scenario::handle_at("button:sketch.finish").is_some(), "{at}: Finish stays reachable");
                }
                // Ribbon tabs stay within their card and outside any closed search field.
                let search = crate::scenario::rect_of("ribbon:search");
                if layout.search != SearchPlace::Header {
                    assert!(search.is_some(), "{at}: the ribbon keeps search");
                }
                let card = crate::scenario::rect_of("ribbon:card").unwrap_or(bar);
                for t in TABS.iter().chain(["SKETCH"].iter()) {
                    if let Some(r) = crate::scenario::rect_of(&format!("toolbar_tab:{t}")) {
                        if let Some(search) = search {
                            assert!(r.right() < search.left() || search.bottom() <= APP_BAR_HEIGHT, "{at}: the {t} tab runs into search");
                        }
                        assert!(r.right() <= card.right(), "{at}: the {t} tab runs past the ribbon");
                    }
                }
                // Every requested End control is either laid out after the tabs, in order,
                // or has a row in More. Check reachability rather than assuming none can yield.
                let mut controls = vec![("titlebar:assistant", "assistant")];
                if layout.search == SearchPlace::Header {
                    controls.push(("titlebar:search", "search"));
                }
                controls.extend([("titlebar:preferences", "settings"), ("appbar:help", "help"), ("titlebar:report", "report")]);
                let tabs_end = crate::scenario::handles("tab:design:").iter().map(|(_, p)| p.x).fold(0.0, f32::max);
                let visible: Vec<_> = controls.iter().filter_map(|(handle, _)| crate::scenario::rect_of(handle)).collect();
                for rect in &visible {
                    assert!(tabs_end < rect.left(), "{at}: document tabs run into an End control");
                }
                for pair in visible.windows(2) {
                    assert!(pair[0].right() <= pair[1].left(), "{at}: title bar controls overlap or change order");
                }
                let hidden: Vec<_> = controls.iter().filter(|(handle, _)| crate::scenario::rect_of(handle).is_none()).map(|(_, id)| *id).collect();
                if !hidden.is_empty() {
                    let sketch_before = h.app.session.active_sketch;
                    h.step(&json!({"click":{"handle":"appbar:overflow"}})).unwrap();
                    h.frames(2);
                    for id in hidden {
                        assert!(
                            crate::scenario::rect_of(&format!("menu:appbar:overflow:{id}")).is_some(),
                            "{at}: {id} is neither visible nor reachable"
                        );
                    }
                    h.step(&json!({"key":"Escape"})).unwrap();
                    h.frames(2);
                    assert_eq!(h.app.session.active_sketch, sketch_before, "closing More leaves the workspace intact");
                }
            }
        }
    }

    /// #7166: a panel whose buttons were all removed keeps one button, its first command's icon,
    /// which opens the panel's drop-down: New Sketch stays reachable from the Model tab instead of
    /// leaving an empty Sketch panel. It takes the room an empty panel took before.
    #[test]
    fn a_panel_without_buttons_keeps_one_that_opens_its_menu() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":900}));
        crate::toolbar_custom::remove(&mut h.app, "MODEL", "sketch.create");
        assert!(crate::toolbar_custom::pinned_on(&h.app, "MODEL", "sketch.create").is_none());
        h.frames(3);
        assert!(crate::scenario::handle_at("button:sketch.create").is_none(), "New Sketch is no longer a full button");
        let panel = crate::scenario::rect_of("panel:MODEL:SKETCH").unwrap();
        assert_eq!(panel.width(), ribbon::COLLAPSED_WIDTH, "the panel takes a collapsed panel's room");
        let button = crate::scenario::handle_at("collapsed:MODEL:SKETCH").expect("the Sketch panel keeps a button");
        assert!(panel.contains(button));
        h.step(&json!({"click":[button.x, button.y]})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("toolbar_dropdown").is_some(), "the button opens the panel's drop-down");
        h.step(&json!({"click":{"handle":"dropdown:sketch.create"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Sketch)), "New Sketch starts from it");
    }
}

#[cfg(test)]
mod mode_return_tab_tests {
    use super::*;

    /// #3250: finishing a sketch goes back to the tab it was started from, not always to MODEL.
    #[test]
    fn finishing_a_sketch_returns_to_the_tab_it_started_from() {
        for start in ["MODEL", "SURFACE", "ASSEMBLE", "INSERT", "INSPECT", "MANAGE", "VIEW"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.ui.tab = start.into();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            assert_eq!(h.app.ui.tab, "SKETCH", "{start}: the sketch tab shows while sketching");
            h.app.run("sketch.finish", json!({})).unwrap();
            assert!(h.app.session.active_sketch.is_none());
            assert_eq!(h.app.ui.tab, start, "{start}: back on the tab the sketch started from");
        }
    }

    /// A second sketch started from another tab returns to that tab, and a start tab that is
    /// not a normal toolbar tab (a stale name) falls back to MODEL.
    #[test]
    fn mode_return_tab_follows_each_sketch_and_falls_back_to_model() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for start in ["SURFACE", "INSPECT"] {
            h.app.ui.tab = start.into();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            assert_eq!(h.app.ui.tab, start);
        }
        let start = "NO SUCH TAB";
        h.app.ui.tab = start.into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert_eq!(h.app.ui.tab, "MODEL", "{start}: falls back to MODEL");
    }
}

#[cfg(test)]
mod command_start_tab_tests {
    use super::*;
    use crate::scenario::Harness;

    /// The issue's starting point: a design with a box, nothing selected, the ribbon on MODEL.
    fn on_model_with_a_box() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.ui.tab = "MODEL".into();
        h.app.status = None;
        h
    }

    /// #10540: a command that only reports a missing parameter or that there is nothing to work
    /// on starts nothing, so the ribbon stays on the tab it was started from, as a disabled
    /// command already does. The commands are the issue's table, started from MODEL.
    #[test]
    fn a_refused_command_leaves_the_ribbon_on_the_tab_it_was_started_from() {
        for id in [
            "occurrence.ground",
            "joint.limits",
            "component.break_link",
            "timeline.dependents",
            "view.rename",
            "view.delete",
            "view.navigate",
            "edit.restore_checkpoint",
            "parameters.move",
            "library.inspect",
            // surface.fair and surface.match open their dialogs (#4644), so they start something.
            "sheet.export_bend_table",
        ] {
            let mut h = on_model_with_a_box();
            h.app.start(id);
            assert_eq!(h.app.ui.tab, "MODEL", "{id}: a refused command leaves the tab where it was");
            assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "{id}: nothing started");
        }
    }

    /// The issue's exact repro through the control channel: Ground from MODEL with nothing
    /// selected says to pick a component (#14911; it used to say `occurrence` must be an id or
    /// name); the status line shows it, the ribbon does not move to ASSEMBLE.
    #[test]
    fn ground_from_command_search_asks_for_a_component_and_stays_on_model() {
        let mut h = on_model_with_a_box();
        h.call("ui.start", json!({"command": "occurrence.ground"}));
        assert_eq!(h.app.ui.tab, "MODEL", "Ground started nothing: the ribbon stays on MODEL");
        let (status, _, _) = h.app.status.clone().expect("the refusal reaches the status line");
        assert_eq!(status, tr!(h.app, "ui.ground_select_first"));
    }

    /// #14911: a placement selected in the Browser plus the ribbon's Ground grounds it, as the
    /// Browser's Placement > Ground does; a second press ungrounds it again.
    #[test]
    fn ribbon_ground_grounds_the_selected_placement() {
        let mut h = on_model_with_a_box();
        let occurrence = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": occurrence, "grounded": false})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        let grounded = |h: &Harness| h.app.session.occurrence_placement(&[occurrence]).is_ok_and(|p| p.grounded);
        assert!(!grounded(&h));
        h.app.start("occurrence.ground");
        assert!(grounded(&h), "the selected placement is grounded: {:?}", h.app.status);
        h.app.start("occurrence.ground");
        assert!(!grounded(&h), "a second press ungrounds it: {:?}", h.app.status);
    }

    /// #14911: most people pick the part in the view, not the Browser. A body or a face of a
    /// placed component, selected in the view, makes the ribbon's Ground ground that placement.
    #[test]
    fn ribbon_ground_grounds_the_placement_of_a_body_or_face_picked_in_the_view() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let occurrence = h.app.run("component.create", json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": occurrence, "grounded": false})).unwrap();
        let grounded = |h: &Harness| h.app.session.occurrence_placement(&[occurrence]).is_ok_and(|p| p.grounded);
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.app.start("occurrence.ground");
        assert!(grounded(&h), "the picked body's placement is grounded: {:?}", h.app.status);
        let face = solidcraft_engine::Sel::Face { body: "Body1".into(), index: 0, point: Default::default() };
        h.app.session.selection = vec![face];
        h.app.start("occurrence.ground");
        assert!(!grounded(&h), "a picked face toggles its placement back: {:?}", h.app.status);
    }

    /// A design with a 40 x 30 x 20 box, saved as a file and inserted into a new design as a
    /// linked component: the app, the component, its placement and the folder the file is in.
    fn with_a_linked_component(name: &str) -> (Harness, u64, u64, std::path::PathBuf) {
        let folder = std::env::temp_dir().join(format!("solidcraft-break-link-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("part.solidcraft");
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        part.execute("file.save", &json!({"path": source})).unwrap();
        let mut h = Harness::new();
        h.app.home.open = false;
        let inserted = h.app.run("component.insert_design", json!({"path": source})).unwrap();
        h.app.ui.tab = "INSERT".into();
        h.app.status = None;
        let (component, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
        (h, component, occurrence, folder)
    }

    /// The ribbon's Break Link ran `component.break_link` with no component, so it always
    /// failed with "`component` must be a component id or name". With a linked component's
    /// placement selected in the Browser it breaks that component's link, and the body stays.
    #[test]
    fn ribbon_break_link_breaks_the_link_of_the_selected_placement() {
        let (mut h, component, occurrence, folder) = with_a_linked_component("placement");
        assert!(h.app.session.doc.links.contains_key(&component));
        let bodies = h.app.session.model.state().bodies.len();
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the link is broken: {:?}", h.app.status);
        assert_eq!(h.app.session.model.state().bodies.len(), bodies, "its bodies stay");
        let (status, _, error) = h.app.status.clone().expect("the status line says which link was broken");
        assert_eq!(status, tr!("ui.break_link_done", name = "part"));
        assert!(!error);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The broken link's component name comes from its design file: shown as it is in German, a
    /// name that reads like an engine sentence is not translated.
    #[test]
    fn german_break_link_status_keeps_a_stitch_diagnostic_component_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        let (mut h, component, occurrence, folder) = with_a_linked_component("german");
        h.app.preferences.language = "de".into();
        for c in std::sync::Arc::make_mut(&mut h.app.session.doc).components.iter_mut().filter(|c| c.id == component) {
            c.name = sentence.to_string();
        }
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the link is broken: {:?}", h.app.status);
        let status = h.app.status.clone().map(|s| s.0).unwrap_or_default();
        let language = solidcraft_ui_text::Locale::for_language("de");
        assert_eq!(status, tr!(language, "ui.break_link_done", name = sentence));
        assert!(!status.contains(&stitch), "{status}");
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Break Link on a flexible hinge says two things (#34020): the joint it removed, and that
    /// the parts move on their own now. Both reach Messages, and the status line keeps the last
    /// warning rather than the plain done, which would hide them.
    #[test]
    fn ribbon_break_link_shows_every_warning_of_a_flexible_subassembly() {
        let folder = std::env::temp_dir().join(format!("solidcraft-break-link-hinge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (base, arm, hinge) = (folder.join("base.sc"), folder.join("arm.sc"), folder.join("hinge.sc"));
        for (path, [length, width, height]) in [(&base, [40, 20, 5]), (&arm, [30, 4, 4])] {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": length, "width": width, "height": height})).unwrap();
            part.execute("file.save", &json!({"path": path})).unwrap();
        }
        let mut assembly = solidcraft_engine_app::session();
        assembly.execute("component.insert_design", &json!({"path": base, "structure": true})).unwrap();
        assembly.execute("component.insert_design", &json!({"path": arm, "translate": [0, 8, 5], "structure": true})).unwrap();
        let origin = |part: &str| json!({"occurrence": part, "point": [0, 10, 7], "z": [0, 0, 1]});
        let joint = json!({"type": "revolute", "name": "Hinge", "flip": true, "limits": [[-90, 90]], "a": origin("base"), "b": origin("arm")});
        assembly.execute("joint.create", &joint).unwrap();
        assembly.execute("file.save", &json!({"path": hinge})).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        let inserted = h.app.run("component.insert_design", json!({"path": hinge, "flexible": true})).unwrap();
        let (component, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
        h.app.ui.tab = "INSERT".into();
        h.app.status = None;
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the link is broken: {:?}", h.app.status);
        let said: Vec<String> = h.app.messages.iter().map(|m| m.text.clone()).collect();
        assert!(said.iter().any(|m| m.contains("removed") && m.contains("Hinge")), "Messages name the removed joint: {said:?}");
        assert!(said.iter().any(|m| m.contains("move on its own")), "Messages say the parts are free now: {said:?}");
        let (status, _, error) = h.app.status.clone().expect("the status line keeps a warning");
        assert!(status.contains("move on its own"), "the last warning stays on the status line: {status}");
        assert_ne!(status, tr!("ui.break_link_done", name = "hinge"));
        assert!(!error);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #36025: a linked design's configuration table stays in its file when the assembly has one,
    /// and the app says so, naming the rows, in Messages and on the status line. The reply's
    /// notices were not shown in the window.
    #[test]
    fn ribbon_break_link_shows_the_configurations_it_leaves_behind() {
        let folder = std::env::temp_dir().join(format!("solidcraft-break-link-configurations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("plate.sc");
        let mut part = solidcraft_engine_app::session();
        part.execute("parameters.add", &json!({"name": "w", "expression": "20 mm"})).unwrap();
        part.execute("solid.box", &json!({"length": 10, "width": "w", "height": 5})).unwrap();
        part.execute("config.configure", &json!({"params": ["w"]})).unwrap();
        part.execute("config.row", &json!({"name": "Narrow", "values": {"param:w": "10 mm"}})).unwrap();
        part.execute("file.save", &json!({"path": source})).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "gap", "expression": "3 mm"})).unwrap();
        h.app.run("config.configure", json!({"params": ["gap"]})).unwrap();
        let inserted = h.app.run("component.insert_design", json!({"path": source})).unwrap();
        let (component, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
        h.app.status = None;
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the link is broken: {:?}", h.app.status);
        let names_the_row = |text: &str| text.contains("plate.sc") && text.contains("Narrow");
        let said: Vec<String> = h.app.messages.iter().map(|m| m.text.clone()).collect();
        assert!(said.iter().any(|m| names_the_row(m)), "Messages name the row left behind: {said:?}");
        let (status, _, error) = h.app.status.clone().expect("the status line keeps the notice");
        assert!(names_the_row(&status), "the notice stays on the status line: {status}");
        assert!(!error);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A body of the linked component picked in the view stands for its placement, as it does
    /// for Ground; so does the component picked in the Browser.
    #[test]
    fn ribbon_break_link_takes_the_component_of_a_picked_body_or_browser_row() {
        let (mut h, component, _, folder) = with_a_linked_component("body");
        let body = h.app.session.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": body}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the picked body's component: {:?}", h.app.status);
        let _ = std::fs::remove_dir_all(folder);

        let (mut h, component, _, folder) = with_a_linked_component("row");
        h.app.tree.picked_components = vec![component];
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the component picked in the Browser: {:?}", h.app.status);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A linked component inside a component that is not linked: a body of it picked in the view
    /// breaks its link (the placement a drag or Ground takes for that body is the outer one,
    /// which has no link), and so does its own placement's row. The outer component selected
    /// breaks nothing: it is not linked.
    #[test]
    fn ribbon_break_link_finds_a_linked_component_inside_one_that_is_not_linked() {
        let nested = |name: &str| {
            let folder = std::env::temp_dir().join(format!("solidcraft-break-link-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let source = folder.join("part.solidcraft");
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
            part.execute("file.save", &json!({"path": source})).unwrap();
            let mut h = Harness::new();
            h.app.home.open = false;
            let holder = h.app.run("component.create", json!({"name": "Holder"})).unwrap();
            let inserted = h.app.run("component.insert_design", json!({"path": source})).unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
            h.app.status = None;
            let ids = (holder["occurrence"].as_u64().unwrap(), inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
            (h, ids, folder)
        };
        let (mut h, (holder, component, occurrence), folder) = nested("nested-body");
        assert_eq!(
            h.app.session.occurrence_placement(&[holder, occurrence]).ok().map(|p| p.component),
            Some(component),
            "the linked part is inside Holder"
        );
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [holder]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(h.app.session.doc.links.contains_key(&component), "Holder is not linked: nothing is broken");
        let body = h.app.session.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": body}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "the picked body's linked component: {:?}", h.app.status);
        let _ = std::fs::remove_dir_all(folder);

        let (mut h, (holder, component, occurrence), folder) = nested("nested-row");
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [holder, occurrence]}]})).unwrap();
        h.app.start("component.break_link");
        assert!(!h.app.session.doc.links.contains_key(&component), "its own placement's row: {:?}", h.app.status);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// With no linked component among what is selected, Break Link says what to pick and changes
    /// nothing: nothing selected, or a component that is not linked.
    #[test]
    fn ribbon_break_link_without_a_linked_component_says_what_to_pick() {
        let (mut h, component, _, folder) = with_a_linked_component("nothing");
        h.app.start("component.break_link");
        let (status, _, error) = h.app.status.clone().expect("it says what to pick");
        assert_eq!(status, tr!(h.app, "ui.break_link_select_first"));
        assert!(!error);
        assert!(h.app.session.doc.links.contains_key(&component), "nothing selected: the link stays");
        let own = h.app.run("component.create", json!({"name": "Own"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [own]}]})).unwrap();
        h.app.status = None;
        h.app.start("component.break_link");
        assert_eq!(h.app.status.clone().map(|(status, _, _)| status), Some(tr!(h.app, "ui.break_link_select_first").to_string()));
        assert!(h.app.session.doc.links.contains_key(&component), "a component that is not linked: the link stays");
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A right-click on a linked component offers Break Link, beside Relink Source, and it
    /// breaks that component's link; a component that is not linked does not offer it.
    #[test]
    fn a_linked_components_menu_offers_break_link() {
        use crate::context_menu::{self, Target};
        let (mut h, component, occurrence, folder) = with_a_linked_component("menu");
        let own = h.app.run("component.create", json!({"name": "Own"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        // Break Link sits in the menu's Component flyout, after Relink Source.
        fn find(items: Vec<crate::ui_kit::Item>) -> Option<crate::ui_kit::Item> {
            items.into_iter().find_map(|item| if item.id == "component.break_link" { Some(item) } else { find(item.children) })
        }
        let offered = |app: &SolveApp, target: Target| find(context_menu::items(app, &target));
        assert!(offered(&h.app, Target::Component { id: own }).is_none(), "not for a component that is not linked");
        assert!(offered(&h.app, Target::Occurrence { path: vec![occurrence] }).is_some(), "on its placement's row too");
        let item = offered(&h.app, Target::Component { id: component }).expect("a linked component offers Break Link");
        assert!(item.enabled);
        context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        assert!(!h.app.session.doc.links.contains_key(&component), "the link is broken: {:?}", h.app.status);
        assert!(offered(&h.app, Target::Component { id: component }).is_none(), "and no longer offered");
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #10540: View Fit, Home and the other view display commands act on the view the same way
    /// however they are started. F6, the navigation bar and the navigator never move the ribbon,
    /// so command search and the VIEW tab's menus must not either.
    #[test]
    fn view_display_commands_keep_the_ribbon_on_the_tab_they_were_started_from() {
        for id in ["view.fit", "view.home", "view.spin", "view.grid", "view.ground_shadow", "view.navigation_bar", "view.visual_style", "view.tool"] {
            let mut h = on_model_with_a_box();
            h.app.ui.tab = "INSPECT".into();
            h.app.start(id);
            assert_eq!(h.app.ui.tab, "INSPECT", "{id}: started from INSPECT, the ribbon stays there");
        }
    }

    /// The other half of #10540: a command that does start still moves the ribbon to its tab —
    /// Extrude's dialog opens and the ribbon follows it to MODEL from INSPECT.
    #[test]
    fn a_command_that_opens_still_moves_the_ribbon_to_its_tab() {
        let mut h = on_model_with_a_box();
        h.app.ui.tab = "INSPECT".into();
        h.app.start("solid.extrude");
        assert!(h.app.dialog.is_some(), "Extrude's dialog opens");
        assert_eq!(h.app.ui.tab, "MODEL", "the ribbon follows the command that started");
    }

    /// A command that runs without a dialog or tool has run: the ribbon keeps the tab it moved
    /// to (#10540's "or it runs"). List Contact Sets answers with the sets, no parameters.
    #[test]
    fn a_command_that_runs_still_moves_the_ribbon() {
        let mut h = on_model_with_a_box();
        h.app.start("contact.list");
        assert_eq!(h.app.ui.tab, "ASSEMBLE", "the command ran: the ribbon stays on its tab");
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    }
}

#[cfg(test)]
mod persistent_ribbon_tests {
    use super::*;
    use crate::scenario::{self, Harness};

    #[test]
    fn surface_toolbar_switches_layout_without_losing_custom_pins() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":2400,"height":1000}));
        h.app.ui.tab = "SURFACE".into();
        h.frames(3);
        let lists = crate::toolbar_custom::panel_lists_for(&h.app, "SURFACE");
        assert_eq!(lists.iter().map(|(p, _, _)| *p).collect::<Vec<_>>(), ["SKETCH", "FORMS", "CREATE", "EDIT", "MESH"]);
        let (_, forms, _) = lists.iter().find(|(p, _, _)| *p == "FORMS").unwrap();
        assert!(forms.iter().any(|command| command.id == "form.prototype.create"));
        let (_, mesh, count) = lists.iter().find(|(p, _, _)| *p == "MESH").unwrap();
        assert_eq!(
            mesh.iter().map(|c| c.id).collect::<Vec<_>>(),
            ["mesh.reduce", "mesh.convert", "mesh.section_stack", "file.insert_mesh", "file.save_mesh"]
        );
        assert_eq!(
            crate::toolbar_custom::buttons(&h.app, "SURFACE", "MESH", mesh, *count).iter().map(|c| c.id).collect::<Vec<_>>(),
            ["mesh.reduce", "mesh.convert"]
        );
        h.step(&json!({"click":{"handle":"panel:SURFACE:CREATE"}})).unwrap();
        assert!(scenario::handle_at("dropdown:surface.thicken").is_some());
        h.step(&json!({"click":{"handle":"panel:SURFACE:CREATE"}})).unwrap();
        assert!(scenario::handle_at("button:mesh.reduce").is_some());
        assert!(scenario::handle_at("button:mesh.convert").is_some());
        crate::toolbar_custom::pin(&mut h.app, "SURFACE", "file.insert_mesh").unwrap();
        h.app.preferences.legacy_surface_toolbar = true;
        h.frames(3);
        let lists = crate::toolbar_custom::panel_lists_for(&h.app, "SURFACE");
        assert_eq!(lists.iter().map(|(p, _, _)| *p).collect::<Vec<_>>(), ["SKETCH", "FORMS", "CREATE", "EDIT", "CONVERT"]);
        let (_, create, count) = lists.iter().find(|(p, _, _)| *p == "CREATE").unwrap();
        assert!(!create.iter().any(|c| c.id == "surface.thicken"));
        assert_eq!(*count, 4);
        let (_, convert, count) = lists.iter().find(|(p, _, _)| *p == "CONVERT").unwrap();
        assert_eq!(convert.iter().map(|c| c.id).collect::<Vec<_>>(), ["surface.thicken", "mesh.convert", "mesh.reduce", "mesh.section_stack"]);
        assert_eq!(*count, 2);
        assert!(scenario::handle_at("button:surface.thicken").is_some());
        assert!(scenario::handle_at("button:mesh.convert").is_some());
        assert!(scenario::handle_at("button:mesh.reduce").is_none());
        assert!(scenario::handle_at("button:file.insert_mesh").is_none(), "Mesh customizations stay hidden in the legacy layout");
        h.app.preferences.legacy_surface_toolbar = false;
        h.frames(3);
        assert!(scenario::handle_at("button:file.insert_mesh").is_some());
        h.call("ui.prefs", json!({"language":"ja"}));
        assert_eq!(ribbon_label(&h.app, "MESH"), "メッシュ");
    }

    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":2400,"height":1000}));
        h.app.session.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.ui.tab = "INSPECT".into();
        for id in PERSISTENT_COMMANDS {
            crate::toolbar_custom::pin(&mut h.app, "INSPECT", id).unwrap();
        }
        h.frames(3);
        h
    }

    fn shapes(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => {
                for s in v {
                    shapes(s, out);
                }
            }
            s => out.push(s.clone()),
        }
    }

    fn button_shapes(h: &Harness, id: &str) -> Vec<egui::Shape> {
        let r = scenario::rect_of(&format!("button:{id}")).unwrap();
        let mut all = Vec::new();
        for s in &h.shapes {
            shapes(&s.shape, &mut all);
        }
        all.into_iter().filter(|s| r.intersects(s.visual_bounding_rect())).collect()
    }

    fn assert_paint(h: &Harness, id: &str, selected: bool) {
        assert_presentation(h, id, selected, true);
    }

    fn assert_presentation(h: &Harness, id: &str, selected: bool, check_fill: bool) {
        let r = scenario::rect_of(&format!("button:{id}")).unwrap();
        let t = Tokens::get();
        let shapes = button_shapes(h, id);
        if check_fill {
            assert_eq!(
                shapes.iter().any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == t.selected_bg)),
                selected && !persistent_kept(&h.app, id),
                "{id} selected fill"
            );
        }
        assert_eq!(shapes.iter().any(|s| matches!(s, egui::Shape::LineSegment { points, stroke } if stroke.width == 2.0 && stroke.color == t.accent && points[0].y == r.bottom() - t.space_4)), selected, "{id} underline");
        if h.app.preferences.ribbon_labels {
            let text = shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Text(s) if r.contains(s.pos) => Some(s),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {id} label"));
            let font = &text.galley.job.sections[0].format.font_id;
            assert_eq!(*font, if selected { crate::ui_kit::type_face::semibold(t.font_body) } else { FontId::proportional(t.font_body) });
            assert_eq!(text.galley.job.sections[0].format.color, if selected { t.selected_ink } else { t.text });
        }
    }

    #[test]
    fn a_section_kept_after_ok_is_marked_on_without_looking_like_a_running_tool() {
        let mut h = harness();
        h.app.preferences.viewport_section_status = true;
        h.app.preferences.persistent_ribbon_pressed = true;
        h.app.session.execute("inspect.section", &json!({"plane":"XY","at":4})).unwrap();
        h.frame();
        let r = scenario::rect_of("button:inspect.section").unwrap();
        let t = Tokens::get();
        let filled = |h: &Harness| {
            button_shapes(h, "inspect.section").iter().any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == t.selected_bg))
        };
        assert!(!filled(&h), "a kept section has no pressed fill");
        assert_presentation(&h, "inspect.section", true, false);
    }

    fn tap(h: &mut Harness, id: &str) {
        let at = scenario::handle_at(&format!("button:{id}")).unwrap();
        let before = h.app.session.status_items();
        h.frame_with(crate::test_support::pointer(at, true));
        assert_eq!(h.app.session.status_items(), before, "pointer-down is not a persistent activation");
        for command in PERSISTENT_COMMANDS {
            // Existing pointer-down paint is transient and may use the same palette fill.
            // The underline, actual weight and published identities distinguish persistence.
            assert_presentation(h, command, before.iter().any(|item| item.command == *command), *command != id);
            assert_eq!(scenario::handle_at(&format!("ribbon:pressed:{command}")).is_some(), before.iter().any(|item| item.command == *command));
        }
        h.frame_with(crate::test_support::pointer(at, false));
    }

    #[test]
    fn persistent_pressed_and_search_pulse_keep_independent_effect_and_paint_authority() {
        let mut h = harness();
        for enabled in [true, false] {
            h.call("ui.prefs", json!({"persistent_ribbon_pressed":enabled,"ribbon_reveal":true}));
            h.app.sbox.reveal = Some(crate::shortcut_box::Reveal {
                id: "inspect.zebra",
                since: h.ctx.input(|input| input.time) - crate::shortcut_box::REVEAL_PULSE / 4.0,
                preview: false,
                back: "INSPECT".into(),
            });
            h.frame();
            let zebra = scenario::rect_of("button:inspect.zebra").unwrap();
            assert_eq!(scenario::rect_of("ribbon:reveal"), Some(zebra));
            assert!(h.app.session.status_items().is_empty(), "a search pulse does not activate an effect");
            assert_presentation(&h, "inspect.zebra", false, false);
            h.app.session.execute("inspect.zebra", &json!({})).unwrap();
            h.frame();
            assert_presentation(&h, "inspect.zebra", enabled, enabled);
            let accent = crate::workspace::tab_accent(&Tokens::get(), "INSPECT");
            assert!(button_shapes(&h, "inspect.zebra").iter().any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.rect == zebra && rect.stroke.width == 2.0 && rect.stroke.color == accent.color.gamma_multiply(h.app.sbox.reveal.as_ref().unwrap().strength(h.ctx.input(|input| input.time), h.ctx.global_style().animation_time > 0.0)))), "the upstream pulse remains painted above the selected background");
            for (id, active) in [("inspect.draft", true), ("inspect.draft", false)] {
                let at = scenario::handle_at(&format!("button:{id}")).unwrap();
                h.frame_with(crate::test_support::pointer(at, true));
                h.frame_with(crate::test_support::pointer(at, false));
                assert_presentation(&h, "inspect.zebra", false, false);
                assert_eq!(h.app.session.status_items().iter().any(|item| item.command == id), active);
                assert_paint(&h, id, active && enabled);
                assert_eq!(scenario::rect_of("ribbon:reveal"), Some(zebra));
            }
            assert!(h.app.session.status_items().is_empty());
            h.app.sbox.reveal = None;
            h.frame();
            assert!(scenario::rect_of("ribbon:reveal").is_none());
        }
    }

    fn open_status_menu(h: &mut Harness, panel: &str) {
        h.app.preferences.ribbon_icon_grid = true;
        h.app.preferences.ribbon_menus_skip_pinned = false;
        h.frames(3);
        h.step(&json!({"click":{"handle":format!("panel:INSPECT:{panel}")}})).unwrap();
        // Exact token colours are checked after the native Area fade, not during its opacity ramp.
        let settle_frames = (h.ctx.global_style().animation_time * 60.0).ceil() as usize + 2;
        h.frames(settle_frames.max(3));
        assert!(scenario::rect_of("toolbar_dropdown").is_some());
    }

    fn close_status_menu(h: &mut Harness, panel: &str) {
        // Use the real header toggle so closing a menu never supplies an idle effect Escape.
        h.step(&json!({"click":{"handle":format!("panel:INSPECT:{panel}")}})).unwrap();
        h.frames(3);
        assert!(scenario::rect_of("toolbar_dropdown").is_none());
    }

    fn assert_status_menu(h: &Harness, id: &str, selected: bool, toggled: Option<egui::accesskit::Toggled>) {
        assert!(scenario::rect_of(&format!("dropdown:{id}")).is_some());
        let command = solidcraft_engine_app::find_command(id).unwrap();
        let items = command_items(&h.app, &[command]);
        assert_eq!(items[0].checked == Some(true), selected, "{id} checked state follows the effect and presentation preferences");
        assert_eq!(items[0].checked, toggled.map(|state| state == egui::accesskit::Toggled::True), "{id} retains the expected check semantics");
        let data = RowData::new(&h.app, command);
        let expected_tip = match (data.tip, data.help.filter(|_| !data.hint)) {
            (Some(tip), Some(help)) => Some(format!("{tip}\n\n{help}")),
            (tip, help) => tip.or(help),
        };
        assert_eq!(items[0].tip, expected_tip);
    }

    #[test]
    fn persistent_menu_uses_actual_section_and_analysis_with_independent_compatibility_preferences() {
        for section in [false, true] {
            for ribbon in [false, true] {
                let mut h = harness();
                h.app.preferences.viewport_analysis_status = false;
                h.app.preferences.viewport_section_status = section;
                h.app.preferences.persistent_ribbon_pressed = ribbon;
                h.app.session.execute("inspect.zebra", &json!({"stripes":14})).unwrap();
                h.app.session.execute("inspect.section", &json!({"plane":"XY","at":4})).unwrap();
                let effects = h.app.session.status_items();
                open_status_menu(&mut h, "SECTION");
                assert_status_menu(&h, "inspect.section", section && ribbon, (section && ribbon).then_some(egui::accesskit::Toggled::True));
                assert_eq!(h.app.session.status_items(), effects);
                close_status_menu(&mut h, "SECTION");
                open_status_menu(&mut h, "SURFACE QUALITY");
                assert_status_menu(&h, "inspect.zebra", ribbon, ribbon.then_some(egui::accesskit::Toggled::True));
                assert_eq!(h.app.session.status_items(), effects, "presentation preferences and menu navigation never mutate effects");
                close_status_menu(&mut h, "SURFACE QUALITY");
            }
        }
    }

    #[test]
    fn persistent_menu_tracks_every_analysis_replacement_queries_and_failed_activation() {
        let mut h = harness();
        h.app.session.execute("inspect.section", &json!({"plane":"YZ","at":3})).unwrap();
        let cut = h.app.session.section.clone();
        for id in PERSISTENT_COMMANDS.iter().copied().filter(|id| *id != "inspect.section") {
            h.app.session.execute(id, &json!({})).unwrap();
            let before = h.app.session.status_items();
            h.app.session.execute("view.status_items", &json!({})).unwrap();
            assert!(h.app.session.execute("inspect.draft", &json!({"pull":[0,0,0]})).is_err());
            assert_eq!(h.app.session.status_items(), before);
            let panel = if matches!(id, "inspect.draft" | "inspect.accessibility" | "inspect.overhang" | "inspect.thickness") {
                "CHECK"
            } else {
                "SURFACE QUALITY"
            };
            open_status_menu(&mut h, panel);
            assert_status_menu(&h, id, true, Some(egui::accesskit::Toggled::True));
            assert_eq!(h.app.session.section, cut, "analysis replacement leaves Section independent");
            close_status_menu(&mut h, panel);
        }
    }

    #[test]
    fn persistent_menu_keeps_native_keyboard_focus_and_active_tooltip() {
        let mut h = harness();
        h.app.session.execute("inspect.section", &json!({"plane":"XY","at":4})).unwrap();
        open_status_menu(&mut h, "SECTION");
        h.step(&json!({"key":"Home"})).unwrap();
        h.frames(3);
        assert!(h.ctx.memory(|memory| memory.has_focus(egui::Id::unique("dropdown_row").with("inspect.section"))));
        assert_status_menu(&h, "inspect.section", true, Some(egui::accesskit::Toggled::True));
        h.step(&json!({"move":{"handle":"dropdown:inspect.section"}})).unwrap();
        h.frames(100);
        let command = solidcraft_engine_app::find_command("inspect.section").unwrap();
        let hint = persistent_hint(&h.app, command, true).unwrap();
        let mut drawn = Vec::new();
        for shape in &h.shapes {
            shapes(&shape.shape, &mut drawn);
        }
        assert!(
            drawn.iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == hint)),
            "the actual grid uses the same native turn-off tooltip"
        );
        assert!(!h.app.session.section.is_empty());
    }

    #[test]
    fn persistent_menu_clear_uses_post_dispatch_session_without_stale_paint_or_cross_effect_clear() {
        for (id, panel) in [("inspect.section", "SECTION"), ("inspect.zebra", "SURFACE QUALITY")] {
            let mut h = harness();
            h.app.session.execute("inspect.zebra", &json!({})).unwrap();
            h.app.session.execute("inspect.section", &json!({"plane":"XY","at":4})).unwrap();
            open_status_menu(&mut h, panel);
            assert_status_menu(&h, id, true, Some(egui::accesskit::Toggled::True));
            let at = scenario::handle_at(&format!("dropdown:{id}")).unwrap();
            let before = h.app.session.status_items();
            h.frame_with(crate::test_support::pointer(at, true));
            assert_eq!(h.app.session.status_items(), before, "pointer down is not activation");
            h.frame_with(crate::test_support::pointer(at, false));
            assert_paint(&h, id, false);
            let command = solidcraft_engine_app::find_command(id).unwrap();
            assert_eq!(command_items(&h.app, &[command])[0].checked, Some(false));
            assert_eq!(!h.app.session.section.is_empty(), id != "inspect.section");
            assert_eq!(h.app.session.analysis.is_some(), id != "inspect.zebra");
        }
    }

    #[test]
    fn section_persistent_ribbon_uses_independent_status_preference_and_active_toggle() {
        let mut h = harness();
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        h.app.session.execute("inspect.section", &json!({"plane":"XY","at":4})).unwrap();
        h.frame();
        assert_paint(&h, "inspect.section", true);
        assert_paint(&h, "inspect.zebra", true);
        h.app.preferences.viewport_analysis_status = false;
        h.frame();
        assert_paint(&h, "inspect.section", true);
        h.app.preferences.viewport_section_status = false;
        h.frame();
        assert_paint(&h, "inspect.section", false);
        assert!(persistent_hint(&h.app, solidcraft_engine_app::find_command("inspect.section").unwrap(), true).is_none());
        assert!(!h.app.session.section.is_empty());
        h.app.preferences.viewport_section_status = true;
        h.app.preferences.persistent_ribbon_pressed = false;
        h.frame();
        assert_paint(&h, "inspect.section", false);
        h.app.preferences.persistent_ribbon_pressed = true;
        h.frames(2);
        tap(&mut h, "inspect.section");
        assert!(h.app.session.section.is_empty() && h.app.session.analysis.is_some());
        assert_paint(&h, "inspect.section", false);
        assert_paint(&h, "inspect.zebra", true);
    }

    #[test]
    fn persistent_commands_derive_all_seven_programmatic_effects_and_clear_without_residue() {
        let mut h = harness();
        for id in PERSISTENT_COMMANDS {
            assert!(!persistent_pressed(&h.app, id));
            h.app.session.execute(id, &if *id == "inspect.section" { json!({"plane":"XY"}) } else { json!({}) }).unwrap();
            h.frame(); // Exactly the first output following the engine mutation.
            assert_eq!(h.app.session.status_items().iter().map(|s| s.command.as_str()).collect::<Vec<_>>(), [*id]);
            for c in PERSISTENT_COMMANDS {
                assert_paint(&h, c, c == id);
            }
            let before = h.app.session.status_items();
            let revision = h.app.session.revision;
            h.frame();
            assert_eq!(h.app.session.status_items(), before);
            assert_eq!(h.app.session.revision, revision);
            h.app.session.execute(id, &json!({"clear":true})).unwrap();
            h.frame();
            assert_paint(&h, id, false);
        }
        for id in ["inspect.minimum_radius", "solid.extrude"] {
            assert!(!persistent_command(id));
        }
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        let before = h.app.session.status_items();
        assert!(h.app.session.execute("inspect.draft", &json!({"pull":[0,0,0]})).is_err());
        h.frame();
        assert_eq!(h.app.session.status_items(), before);
        assert_paint(&h, "inspect.zebra", true);
    }

    #[test]
    fn persistent_replacement_and_toggle_are_correct_in_the_click_release_frame_both_directions() {
        for labels in [true, false] {
            let mut h = harness();
            h.app.preferences.ribbon_labels = labels;
            crate::toolbar_custom::reorder(&mut h.app, "INSPECT", "inspect.draft", "SURFACE QUALITY", Some("inspect.zebra"));
            h.frames(2);
            for id in ["inspect.zebra", "inspect.draft", "inspect.zebra", "inspect.continuity", "inspect.environment_map"] {
                tap(&mut h, id); // No settling frame after release.
                assert_eq!(h.app.session.status_items().iter().map(|s| s.command.as_str()).collect::<Vec<_>>(), [id]);
                for c in PERSISTENT_COMMANDS {
                    assert_paint(&h, c, *c == id);
                }
                let c = solidcraft_engine_app::find_command(id).unwrap();
                assert_eq!(
                    persistent_hint(&h.app, c, true),
                    Some(format!("Turn off {} · Esc", h.app.tr_label(crate::workspace::ribbon_button_label(c))))
                );
            }
            tap(&mut h, "inspect.environment_map");
            assert!(h.app.session.status_items().is_empty());
            assert_paint(&h, "inspect.environment_map", false);
            tap(&mut h, "inspect.continuity");
            tap(&mut h, "inspect.continuity");
            assert!(h.app.session.status_items().is_empty());
            assert_paint(&h, "inspect.continuity", false);
        }
    }

    #[test]
    fn persistent_presentation_preference_preserves_old_help_and_legacy_two_effects() {
        let mut h = harness();
        h.call("ui.prefs", json!({"single_surface_analysis":false}));
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        h.app.session.execute("inspect.continuity", &json!({})).unwrap();
        h.frame();
        assert_eq!(h.app.session.status_items().len(), 2);
        assert_paint(&h, "inspect.zebra", true);
        assert_paint(&h, "inspect.continuity", true);
        let before = h.app.session.status_items();
        h.app.preferences.persistent_ribbon_pressed = false;
        h.frame();
        for id in PERSISTENT_COMMANDS {
            assert_paint(&h, id, false);
        }
        assert_eq!(h.app.session.status_items(), before);
        let label = h.app.tr_label(solidcraft_engine_app::find_command("inspect.zebra").unwrap().info(&h.app.session).label);
        let old_node = h
            .output
            .accesskit_update
            .as_ref()
            .and_then(|tree| tree.nodes.iter().find(|(_, n)| n.label() == Some(label)))
            .map(|(_, n)| n)
            .expect("old neutral accessible button label");
        assert_eq!(old_node.toggled(), None, "the old presentation makes no false inactive-effect announcement");
        assert!(persistent_hint(&h.app, solidcraft_engine_app::find_command("inspect.zebra").unwrap(), true).is_none());
        h.app.preferences.persistent_ribbon_pressed = true;
        h.frame();
        assert_paint(&h, "inspect.zebra", true);
        assert_paint(&h, "inspect.continuity", true);
        h.app.last_command = Some(("inspect.draft".into(), "Draft".into()));
        h.frame();
        assert_paint(&h, "inspect.draft", false);
        assert!(persistent_hint(&h.app, solidcraft_engine_app::find_command("inspect.zebra").unwrap(), false).is_none());
        // (Weld Check is a view toggle, as Component Colors: its button turns it off, Esc does not, and the tip promises no Esc, W69)
        h.app.session.set_weld_check(true);
        assert!(persistent_pressed(&h.app, state::WELD_CHECK));
        assert!(persistent_hint(&h.app, solidcraft_engine_app::find_command(state::WELD_CHECK).unwrap(), true).is_none());
    }

    #[test]
    fn persistent_selected_shapes_and_real_semibold_survive_every_colour_vision_mode() {
        let mut h = harness();
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        for dark in [false, true] {
            for vision in ["off", "protan", "deutan", "tritan"] {
                h.call("ui.prefs", json!({"theme":if dark { "dark" } else { "light" },"color_vision":vision}));
                h.frame();
                assert_paint(&h, "inspect.zebra", true);
                assert_paint(&h, "inspect.curvature_map", false);
            }
        }
        let painter = h.ctx.layer_painter(egui::LayerId::background());
        let plain = ribbon::button_galley_weight(&painter, "Zebra", 150.0, Tokens::get().text, false);
        let heavy = ribbon::button_galley_weight(&painter, "Zebra", 150.0, Tokens::get().text, true);
        assert!((plain.size().x - heavy.size().x).abs() > 0.1, "actual 600-weight face has different glyph metrics");
    }

    #[test]
    fn persistent_keyboard_focus_uses_native_response_and_clears_with_space() {
        let mut h = harness();
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        h.frame();
        let at = scenario::handle_at("button:inspect.zebra").unwrap();
        // A pointer press establishes the real existing response's keyboard focus.
        h.frame_with(crate::test_support::pointer(at, true));
        h.frame_with(crate::test_support::pointer(at, false));
        let id = h.ctx.memory(|m| m.focused()).expect("native ribbon response is focusable");
        assert!(h.app.session.status_items().is_empty());
        h.ctx.memory_mut(|m| m.request_focus(id));
        h.frame_with(crate::test_support::key(egui::Key::Space));
        assert_eq!(h.app.session.status_items().len(), 1);
        assert_paint(&h, "inspect.zebra", true);
        assert!(scenario::rect_of("ribbon:focus:inspect.zebra").is_some());
        let node = h
            .output
            .accesskit_update
            .as_ref()
            .and_then(|tree| tree.nodes.iter().find(|(_, n)| n.label() == Some("Zebra")))
            .map(|(_, n)| n)
            .expect("accessible native Zebra button");
        assert_eq!(node.role(), egui::accesskit::Role::Button);
        assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
    }

    #[test]
    fn persistent_tooltip_is_the_exact_translated_visible_label_and_old_help_is_reachable() {
        let mut h = harness();
        h.app.session.execute("inspect.zebra", &json!({})).unwrap();
        for language in ["en", "de", "ja"] {
            h.call("ui.prefs", json!({"language":language}));
            let command = solidcraft_engine_app::find_command("inspect.zebra").unwrap();
            let name = h.app.tr_label(crate::workspace::ribbon_button_label(command));
            let expected = tr!(solidcraft_ui_text::Locale::for_language(language), "ui.viewport_status_clear_hint", name = name);
            assert_eq!(persistent_hint(&h.app, command, true), Some(expected.clone()));
            let at = scenario::handle_at("button:inspect.zebra").unwrap();
            h.frame_with(vec![egui::Event::PointerMoved(at)]);
            h.frames(100);
            let mut all = Vec::new();
            for shape in &h.shapes {
                shapes(&shape.shape, &mut all);
            }
            assert!(all.iter().any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == expected)), "actual tooltip {expected}");
        }
        h.app.preferences.persistent_ribbon_pressed = false;
        h.frame_with(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
        h.frame_with(vec![egui::Event::PointerMoved(scenario::handle_at("button:inspect.zebra").unwrap())]);
        h.frames(100);
        assert!(persistent_hint(&h.app, solidcraft_engine_app::find_command("inspect.zebra").unwrap(), true).is_none());
        assert_paint(&h, "inspect.zebra", false);
    }

    #[test]
    fn persistent_dropdown_clear_keeps_native_pin_and_command_routes() {
        let mut h = harness();
        h.app.session.execute("inspect.environment_map", &json!({})).unwrap();
        h.frame();
        h.step(&json!({"click":{"handle":"panel:INSPECT:SURFACE QUALITY"}})).unwrap();
        assert!(scenario::handle_at("dropdown:inspect.environment_map").is_some());
        h.step(&json!({"click":{"handle":"dropdown:inspect.environment_map"}})).unwrap();
        assert!(h.app.session.status_items().is_empty());
        assert_paint(&h, "inspect.environment_map", false);
    }

    #[test]
    fn persistent_registration_preserves_live_continuity_tool_without_a_status_item() {
        let mut h = harness();
        h.app.start("inspect.continuity");
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("inspect.continuity"));
        h.app.session.execute("inspect.continuity", &json!({"clear":true})).unwrap();
        h.frame();
        assert!(h.app.session.status_items().is_empty());
        assert_eq!(scenario::count_of("ribbon:pressed"), Some(0.0));
        assert_presentation(&h, "inspect.continuity", false, false);
        let r = scenario::rect_of("button:inspect.continuity").unwrap();
        let accent = crate::workspace::tab_accent(&Tokens::get(), "INSPECT");
        assert!(
            button_shapes(&h, "inspect.continuity")
                .iter()
                .any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == accent.soft && s.stroke.color == accent.color)),
            "the real live tool retains its transient indication"
        );
        h.app.session.execute("inspect.continuity", &json!({})).unwrap();
        h.frame();
        assert_paint(&h, "inspect.continuity", true);
        // A dialog's last-command fallback must not invent an analysis tool.
        h.app.tool = None;
        h.app.start("solid.box");
        assert!(h.app.dialog.is_some());
        h.app.ui.tab = "INSPECT".into();
        h.app.last_command = Some(("inspect.zebra".into(), "Zebra".into()));
        h.frame();
        assert_paint(&h, "inspect.zebra", false);
        let r = scenario::rect_of("button:inspect.zebra").unwrap();
        assert!(
            !button_shapes(&h, "inspect.zebra")
                .iter()
                .any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == accent.soft && s.stroke.color == accent.color)),
            "last_command is not a live analysis tool"
        );
    }

    #[test]
    fn persistent_click_clear_and_replacement_remove_old_tool_paint_in_the_release_frame() {
        fn no_tool_paint(h: &Harness) {
            let r = scenario::rect_of("button:inspect.continuity").unwrap();
            let accent = crate::workspace::tab_accent(&Tokens::get(), "INSPECT");
            assert!(
                !button_shapes(h, "inspect.continuity")
                    .iter()
                    .any(|s| matches!(s, egui::Shape::Rect(s) if s.rect == r && s.fill == accent.soft && s.stroke.color == accent.color)),
                "no captured old live-tool fill/border after dispatch"
            );
            assert!(scenario::handle_at("ribbon:pressed:inspect.continuity").is_none());
            assert_paint(h, "inspect.continuity", false);
        }
        for labels in [true, false] {
            let mut h = harness();
            h.app.preferences.ribbon_labels = labels;
            crate::toolbar_custom::reorder(&mut h.app, "INSPECT", "inspect.continuity", "SURFACE QUALITY", Some("inspect.environment_map"));
            h.frames(2);
            tap(&mut h, "inspect.continuity");
            assert!(h.app.tool.is_some());
            tap(&mut h, "inspect.continuity");
            assert!(h.app.tool.is_none() && h.app.session.status_items().is_empty());
            no_tool_paint(&h);
            tap(&mut h, "inspect.continuity");
            tap(&mut h, "inspect.environment_map");
            assert!(h.app.tool.is_none());
            assert_eq!(h.app.session.status_items()[0].command, "inspect.environment_map");
            no_tool_paint(&h);
            assert_paint(&h, "inspect.environment_map", true);
        }
    }
}

#[cfg(test)]
mod quick_access_tests {
    use crate::scenario::{Harness, handle_at, rect_of};
    use serde_json::json;

    fn pick(h: &mut Harness, handle: &str, item: &str) {
        h.frames(3);
        h.step(&json!({"click":{"handle": handle},"button":"right"})).unwrap();
        h.frames(3);
        assert!(h.app.viewport.context_menu.is_some(), "{handle}: the right-click opens the command's menu");
        h.step(&json!({"widget": item})).unwrap_or_else(|e| panic!("{handle}: {item}: {e}"));
        h.frames(3);
    }

    /// The quick-access bar (#10223) is empty and not drawn by default; a ribbon button's menu
    /// adds its command after Save, Undo and Redo, a drag along the bar reorders the buttons, a
    /// click starts the command, and the button's own menu removes it. The list is kept with the
    /// toolbar's saved customisations.
    #[test]
    fn ribbon_commands_are_added_reordered_started_and_removed_from_the_quick_access_bar() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.frames(3);
        assert!(h.app.toolbar_custom.quick_access.is_empty(), "empty by default");
        assert!(rect_of("appbar:quick_access").is_none(), "and not drawn");

        pick(&mut h, "button:solid.extrude", "Add to Quick Access");
        pick(&mut h, "button:solid.fillet", "Add to Quick Access");
        assert_eq!(h.app.toolbar_custom.quick_access, ["solid.extrude", "solid.fillet"]);
        h.frames(2);
        let bar = rect_of("appbar:quick_access").unwrap();
        let redo = rect_of("appbar:redo").unwrap();
        assert!(bar.left() >= redo.right() && bar.center().y == redo.center().y, "after Redo: {bar:?} {redo:?}");
        let extrude = handle_at("appbar:quick:solid.extrude").unwrap();
        let fillet = handle_at("appbar:quick:solid.fillet").unwrap();
        assert!(extrude.x < fillet.x, "in the order they were added");

        // Dragged before Extrude, Fillet comes first.
        h.app.start("ui.appBarCustomize");
        h.frames(3);
        // Edit-mode separator slots and card padding move these buttons.
        let extrude = handle_at("appbar:quick:solid.extrude").unwrap();
        let fillet = handle_at("appbar:quick:solid.fillet").unwrap();
        h.step(&json!({"drag": [[fillet.x, fillet.y], [extrude.x - 10.0, extrude.y]]})).unwrap();
        h.frames(3);
        let ordered: Vec<_> = h.app.toolbar_custom.app_bar.items.iter().filter_map(|p| p.id.strip_prefix("quick:")).collect();
        assert_eq!(ordered, ["solid.fillet", "solid.extrude"]);
        h.app.start("ui.appBarCustomize");
        h.frames(3);

        // Saved with the toolbar and read back.
        let saved = h.app.toolbar_custom.prefs();
        let mut reloaded = crate::toolbar_custom::ToolbarCustom::default();
        reloaded.load(&saved);
        assert_eq!(reloaded.app_bar, h.app.toolbar_custom.app_bar);
        reloaded.load(&json!({"version": 3, "quick_access": ["solid.extrude", "solid.extrude", 7, "", "no.such.command"]}));
        assert_eq!(reloaded.quick_access, ["solid.extrude", "no.such.command"], "each once; unknown ids kept but not drawn");

        // A click starts the command as its ribbon button does.
        h.step(&json!({"click":{"handle":"appbar:quick:solid.extrude"}})).unwrap();
        h.frames(2);
        assert_eq!(
            h.app.tool.as_ref().map(|t| t.cmd.to_string()).or_else(|| h.app.last_command.as_ref().map(|(id, _)| id.clone())).as_deref(),
            Some("solid.extrude")
        );
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);

        // The bar menu hides a placement; the ribbon menu can still remove a pinned command.
        pick(&mut h, "appbar:quick:solid.extrude", "Hide");
        assert!(!h.app.toolbar_custom.app_bar.items.iter().find(|p| p.id == "quick:solid.extrude").unwrap().shown);
        pick(&mut h, "button:solid.fillet", "Remove from Quick Access");
        assert_eq!(h.app.toolbar_custom.quick_access, ["solid.extrude"]);
        h.frames(2);
        assert!(rect_of("appbar:quick_access").is_none());
        assert!(h.app.session.doc.features.is_empty(), "nothing in the design changed");
    }

    /// A quick-access click starts exactly the pinned variant and leaves the family's remembered
    /// ribbon choice alone.
    #[test]
    fn a_quick_access_click_on_a_family_variant_keeps_the_remembered_ribbon_choice() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        h.app.start("sketch.rectangle.three_point");
        h.settle();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.preferences.sketch_variants.resolve("sketch.rectangle.two_point"), "sketch.rectangle.three_point");

        h.app.toolbar_custom.quick_access = vec!["sketch.rectangle.center".to_string()];
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:quick:sketch.rectangle.center"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd.to_string()).as_deref(), Some("sketch.rectangle.center"));
        assert_eq!(
            h.app.preferences.sketch_variants.resolve("sketch.rectangle.two_point"),
            "sketch.rectangle.three_point",
            "the ribbon's Rectangle button still starts its remembered choice"
        );
    }
}
