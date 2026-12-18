//! The FieldCraft workspace: another Craft app live inside this window, as its own process
//! (docs/docking-protocol.md). Chosen in the Workspace menu like Design, Drawing and Render, it
//! starts FieldCraft and shows it in the viewport, where FieldCraft draws its browser and views;
//! Design's panels close. SolidCraft decides what of FieldCraft it shows: FieldCraft's workspaces
//! (Mesh, Model, Results: its tool sets) are rows of SolidCraft's Workspace menu, and the one chosen
//! draws its ribbon in SolidCraft's ribbon card (feature `surfaces`), beside SolidCraft's own
//! switcher: one ribbon. Another workspace hides FieldCraft, still running, so coming back is
//! instant; `app.dock.close` (Close FieldCraft, in command search) ends it.
//!
//! The design open in SolidCraft is FieldCraft's geometry (feature `design`): entering the
//! workspace names its file to FieldCraft, the saved file or, with unsaved changes, a copy written
//! to SolidCraft's cache folder, again only when the design changed since; FieldCraft opens it as its
//! own Open would and keeps its mesh and setup across changes.
//!
//! Back in Design, FieldCraft's results show on the design (feature `layer3d`): SolidCraft sends its
//! camera and lays FieldCraft's 3D layer, drawn from that camera on a transparent background, over
//! its own view. FieldCraft draws nothing there until it has results.
//!
//! File › Save (and Save As) saves FieldCraft's simulation too, while FieldCraft runs inside, shown
//! or not: SolidCraft asks it (`Save`, feature `document`) and says how it went in the status line.
//!
//! `app.dock.open` and `app.dock.close` do the same for scripts and agents; the engine only
//! checks and echoes them (`cmd/dock.rs`).
//!
//! The same on the desktop and in the browser: every feature is the docking session's
//! ([`craft_dock::HostSession`]). Only how FieldCraft runs and shows differs, and that is
//! [`craft_dock::Host`]'s and [`craft_dock::panel`]'s: on the desktop a process drawing into
//! textures shared with this window's GPU device, which forwards it the pointer and keys over the
//! area it fills; in the browser its own page in an `iframe` over that area (or a window of its
//! own), which takes its input itself, with no 3D layer (docs/docking-protocol.md, "On the web").

mod agents;

use std::time::Duration;

use craft_dock::locate::Known;
use craft_dock::panel::GuestPanel;
use craft_dock::protocol::{Grid, GridPlane, Role, UpAxis, ViewState, VisualStyle};
use craft_dock::{Host, HostConfig, HostEvent};
use serde_json::{Value, json};
use solidcraft_engine::schema::dock::DockApp;

use crate::SolveApp;

/// The app's own name, not translated: in its messages and under the workspace's row.
pub const LABEL: &str = "FieldCraft";
/// The workspace's id (`ui.workspace`): one Simulation workspace, whatever FieldCraft's own
/// workspaces are. SolidCraft enables every one of them and FieldCraft shows their tabs in one
/// row; on its own FieldCraft keeps them apart.
pub const WORKSPACE: &str = "simulation";
/// Its icon in the switcher and the menu until the app has given its own ([`icon`]).
pub const ICON: &str = "display";
/// The name the app's own icon is drawn under ([`crate::ui_kit::icons::set_picture`]).
const PICTURE: &str = "dock:fieldcraft";

/// Who SolidCraft is to an app docked in it, or to the app it is docked in.
pub fn app_info() -> craft_dock::AppInfo {
    craft_dock::AppInfo::new("SolidCraft", env!("CARGO_PKG_VERSION"))
}

/// SolidCraft's look as it draws it now: its palette (its theme, the user's accent, the colour
/// vision mode), whether it is dark, and its icon colours. Compared each frame; the look is built
/// from it only when it changed ([`look_of`]).
pub(crate) type LookNow = (solidcraft_theme::Tokens, bool, Option<crate::icon_svg::Palette>);

pub(crate) fn look_now() -> LookNow {
    (solidcraft_theme::Tokens::get(), solidcraft_theme::is_dark(), crate::icon_svg::theme_palette_state().map(|(_, palette)| palette))
}

/// The look an app docked in SolidCraft takes as its own (feature `look`): every table a theme
/// file sets, written from what SolidCraft draws with.
pub(crate) fn look_of((tokens, dark, icons): LookNow) -> craft_dock::protocol::Look {
    let crate::theme_files::LookTables { colors, radii, borders, icon_palette } = crate::theme_files::look_tables(&tokens, icons);
    craft_dock::protocol::Look { dark, colors, radii, borders, icon_palette }
}

/// Run `action`, which a key pressed in the app inside asked for (`keys.pressed`), as if its key
/// were pressed in this window: the key goes into a later frame's input, where SolidCraft keeps it.
/// Only the actions whose commands SolidCraft owns.
pub(crate) fn press_as_own(app: &mut SolveApp, action: &str) {
    let Some(shortcut) = crate::keymap::owned_key(app, action) else {
        log::warn!("dock: {LABEL} asked for {action}, which is not SolidCraft's to run");
        return;
    };
    let (key, modifiers) = (shortcut.logical_key, shortcut.modifiers);
    app.synthetic.extend([
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
}

/// SolidCraft's keys for each action both apps have (feature `keys`): the user's own, else the
/// keyboard profile's, else the defaults.
pub(crate) fn bindings_of(app: &SolveApp) -> craft_dock::protocol::Bindings {
    crate::keymap::action_keys(app)
        .map(|(action, keys)| {
            let chords = keys.iter().filter_map(|key| crate::keymap::shortcut(key)).map(craft_dock::input::chord_of).collect();
            (action.to_owned(), chords)
        })
        .collect()
}

#[derive(Default)]
pub struct State {
    /// The window's GPU, which the app's frames are drawn with on the desktop.
    render_state: Option<egui_wgpu::RenderState>,
    /// The window's context, which the app's messages wake.
    ctx: Option<egui::Context>,
    hosted: Option<Hosted>,
    /// Whether the workspace is the one shown (the app runs on, hidden, when it is not).
    shown: bool,
    /// The app's own icon is drawn under [`PICTURE`] ([`keep_icon`]).
    icon_drawn: bool,
    /// The user chose the workspace while the app starts: it shows once the app is ready
    /// ([`Host::is_ready`]), and until then the window stays where it was and says how far it is.
    entering: bool,
    /// What the app said while the view was drawn, for the next frame's status line.
    said: Vec<(String, bool)>,
    /// Where the app's panel and ribbon were last shown, in this window's points (`ui.inspect`).
    panel_at: Option<egui::Rect>,
    ribbon_at: Option<egui::Rect>,
    /// The window's pixels per point when the panel was last shown.
    pixels_per_point: f32,
}

/// Where the app inside shows (`ui.inspect`'s `dock`): its panel and its ribbon in this window, in
/// points, while its workspace shows it, with the points' size in pixels.
pub(crate) fn inspect(app: &SolveApp) -> Value {
    let state = &app.dock_workspace;
    let rect = |r: egui::Rect| json!([r.left(), r.top(), r.width(), r.height()]);
    let shown = active(app);
    json!({
        "active": shown,
        "panel": state.panel_at.filter(|_| shown).map(rect),
        "ribbon": state.ribbon_at.filter(|_| shown).map(rect),
        "pixels_per_point": state.pixels_per_point,
        "icon": icon(app),
        "hosting": state.hosted.is_some(),
        // The app in a window of its own, or moving there.
        "in_window": state.hosted.as_ref().is_some_and(|hosted| hosted.host.is_undocked()),
        // How many times SolidCraft gave the app its view (`view.set`).
        "view_serial": state.hosted.as_ref().and_then(|hosted| hosted.host.with_session_ref(|session| session.view_serial())),
        // SolidCraft's own ribbon card, where the app's ribbon shows while its workspace does.
        "ribbon_card": crate::scenario::rect_of("ribbon:card").map(rect),
    })
}

impl State {
    /// Whether the workspace shows the app: chosen, and the app in this window, not in one of its
    /// own.
    fn in_view(&self) -> bool {
        self.shown && self.hosted.as_ref().is_some_and(|hosted| !hosted.host.is_undocked())
    }
}

/// The app inside: its host (a process on the desktop, a page in the browser), how its surfaces
/// show, and every feature's state the window keeps for it.
struct Hosted {
    which: DockApp,
    known: Known,
    /// The tool sets shown: every FieldCraft workspace, unless the opener chose.
    tool_sets: Vec<String>,
    host: Host,
    panel: GuestPanel,
    /// FieldCraft's ribbon, in SolidCraft's ribbon card.
    ribbon: GuestPanel,
    /// FieldCraft's 3D layer, over SolidCraft's view.
    layer: GuestPanel,
    /// Why the app stopped, once it has.
    stopped: Option<String>,
    /// The design given to the app, and a change waiting for the user to pause.
    design: DesignSharing,
    /// The view the user made in the app's viewport, not yet taken as SolidCraft's own.
    view: Option<ViewState>,
    /// The look last given to the app's session, as it was made, and that session (feature `look`).
    look: Option<(LookNow, u64)>,
    /// The actions the app asked for with a key pressed in it (feature `keys`), run next frame.
    pressed: Vec<String>,
    /// What the user last copied in the app, for this window's clipboard.
    copied: Option<String>,
    /// The app's runs of SolidCraft's commands, waiting for this frame (feature `commands`).
    guest_runs: Vec<(u64, String, Value)>,
    /// The control channel's requests for the app, waiting for its answers.
    asking: Vec<delegate::Asking>,
    /// Whether each command offered to the app's session can run, as last told to it.
    offered_enabled: Option<(Vec<craft_dock::commands::Enabled>, u64)>,
    /// Where the app's panel was last shown, in screen points: its own window opens there.
    panel_at: Option<egui::Rect>,
    /// Whether the app was in a window of its own as this frame began: one that ends there was
    /// closed by its user.
    in_window: bool,
    /// How the app last left a window of its own, for this frame to act on: docked back (its
    /// workspace shows again), its window closed (it is kept, hidden), or stopped there.
    left_window: Option<LeftWindow>,
    /// The move back the session asked of the app whose window was closed: its answer shows
    /// nothing ([`HostEvent::UndockClosed`]).
    closing: Option<u64>,
    /// The app's MCP tools, for SolidCraft's agents (feature `mcp`).
    agents: agents::Agents,
    /// The icon the app's session gave, not yet kept ([`keep_icon`]).
    given_icon: Option<craft_dock::session::Asset>,
}

/// The app's host, as the delegated control requests reach it, and where its panel was last shown,
/// where its own window opens.
struct Inside<'a> {
    host: &'a mut Host,
    panel_at: Option<egui::Rect>,
}

impl delegate::Inside for Inside<'_> {
    fn run(&mut self, run: craft_dock::commands::Run, timeout: Duration) -> Result<u64, String> {
        session(self.host, |session| session.run(run, Some(timeout)))
    }

    fn list_commands(&mut self, timeout: Duration) -> Result<u64, String> {
        session(self.host, |session| session.list_commands(Some(timeout)))
    }

    fn cancel_within(&mut self, req: u64, grace: Duration) -> Result<(), String> {
        session(self.host, |session| session.cancel_within(req, grace).map(|_| req)).map(|_| ())
    }

    fn place(&mut self, docked: bool) -> Result<u64, String> {
        let moved =
            if docked { self.host.dock() } else { self.host.undock(self.panel_at.map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()])) };
        moved.map_err(|e| e.to_string())
    }
}

/// Act through the app's session, which a page in the browser may not have yet.
fn session<T>(host: &mut Host, act: impl FnOnce(&mut craft_dock::HostSession<craft_dock::HostSender>) -> craft_dock::Result<T>) -> Result<T, String> {
    match host.with_session(act) {
        Some(result) => result.map_err(|e| e.to_string()),
        None => Err("it has not said hello yet".to_owned()),
    }
}

impl Hosted {
    /// Move the app into a window of its own, where its panel was, or back into this window
    /// (feature `undock`). Returns the request, whose answer comes as an event.
    fn place(&mut self, docked: bool) -> Result<u64, String> {
        delegate::Inside::place(&mut Inside { host: &mut self.host, panel_at: self.panel_at }, docked)
    }

    /// Whether the app's session agreed `feature`.
    fn speaks(&mut self, feature: (&str, u32)) -> bool {
        self.host.with_session(|session| session.is_connected() && session.speaks(feature)).unwrap_or(false)
    }
}

fn known(which: DockApp) -> Known {
    match which {
        DockApp::Fieldcraft => craft_dock::locate::FIELDCRAFT,
    }
}

/// Whether the Workspace menu offers FieldCraft: it can be started here (on this computer, or its
/// page known to this page's build) and the window draws with the GPU.
fn available(app: &SolveApp) -> bool {
    let state = &app.dock_workspace;
    state.hosted.is_some() || (state.render_state.is_some() && Host::available(&known(DockApp::Fieldcraft)))
}

/// Whether the FieldCraft workspace is the one shown. Never while FieldCraft is in a window of its
/// own: SolidCraft then shows the workspace it was in before (docs/docking-protocol.md, Undocking).
pub fn active(app: &SolveApp) -> bool {
    app.dock_workspace.in_view()
}

/// Take out of `events` the keys and typing that go to the app inside: every key SolidCraft does not
/// keep (`keeps`), with the text, copy, cut and paste events.
fn take_guest_keys(events: &mut Vec<egui::Event>, keeps: impl Fn(egui::Key, egui::Modifiers) -> bool) -> Vec<egui::Event> {
    let (guest, host): (Vec<_>, Vec<_>) = std::mem::take(events).into_iter().partition(|event| match event {
        egui::Event::Key { key, modifiers, .. } => !keeps(*key, *modifiers),
        egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
        _ => false,
    });
    *events = host;
    guest
}

/// SolidCraft's shortcuts for this frame's keys (`shortcuts`, the toolbar's), each key to its owner:
/// while the app inside has the keyboard, only on the keys SolidCraft keeps (its window's and those of
/// the commands it owns, [`crate::keymap::kept_while_docked`]); the rest stay for the app inside,
/// whose panel forwards them later in the frame.
pub(crate) fn shortcuts(app: &mut SolveApp, ctx: &egui::Context, shortcuts: impl FnOnce(&mut SolveApp, &egui::Context)) {
    let Some(hosted) = app.dock_workspace.hosted.as_ref().filter(|hosted| hosted.host.guest_has_keyboard()) else {
        shortcuts(app, ctx);
        return;
    };
    let guest = ctx.input_mut(|input| take_guest_keys(&mut input.events, |key, modifiers| hosted.host.keeps(key, modifiers)));
    shortcuts(app, ctx);
    // Back for the app inside: its panel forwards them when it is drawn.
    ctx.input_mut(|input| input.events.extend(guest));
}

/// Show the Simulation workspace, starting FieldCraft when it is not running, or docking it back
/// when it is in a window of its own.
pub(crate) fn enter(app: &mut SolveApp) -> Result<(), String> {
    let state = &mut app.dock_workspace;
    if let Some(hosted) = &state.hosted {
        if hosted.host.is_undocked() {
            return app.run("app.dock.dock", json!({})).map(|_| ());
        }
        // Shown at once when it is ready; else once it is.
        state.shown = hosted.host.is_ready();
        state.entering = !state.shown;
        return Ok(());
    }
    app.run("app.dock.open", json!({})).map(|_| ())
}

/// The Workspace menu's Simulation row (`id` and label), when FieldCraft can be started here.
pub(crate) fn menu_rows(app: &SolveApp) -> Vec<(String, String)> {
    if available(app) { vec![(WORKSPACE.to_owned(), switcher_name())] } else { Vec::new() }
}

/// The workspace's options while it is shown: open FieldCraft in a window of its own (feature
/// `undock`).
pub(crate) fn options_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    if !active(app) || !undockable(app) {
        return Vec::new();
    }
    let item = crate::context_menu::cmd(app, "app.dock.undock", "Open FieldCraft in its own window");
    vec![item.with(json!({})), crate::ui_kit::Item::sep()]
}

/// The Workspace menu's rows for FieldCraft in a window of its own: dock it back, or close it.
/// Its Simulation row docks it back too ([`enter`]).
pub(crate) fn workspace_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    if !app.dock_workspace.hosted.as_ref().is_some_and(|hosted| hosted.host.is_undocked()) {
        return Vec::new();
    }
    vec![
        crate::context_menu::cmd(app, "app.dock.dock", "Dock FieldCraft").with(json!({})),
        crate::context_menu::cmd(app, "app.dock.close", "Close FieldCraft").with(json!({})),
    ]
}

/// Whether the app open inside can move into a window of its own and back (feature `undock`).
fn undockable(app: &SolveApp) -> bool {
    app.dock_workspace.hosted.as_ref().is_some_and(|hosted| hosted.host.movable())
}

/// The workspace id shown now ([`WORKSPACE`]), while the Simulation workspace is.
pub(crate) fn current_id(app: &SolveApp) -> Option<String> {
    active(app).then(|| WORKSPACE.to_owned())
}

/// The workspace's name in the switcher and the menu.
pub(crate) fn switcher_name() -> String {
    tr!("ui.workspace_simulation").to_string()
}

/// Leave the FieldCraft workspace for another; FieldCraft keeps running out of sight.
pub(crate) fn hide(app: &mut SolveApp) {
    app.dock_workspace.shown = false;
    app.dock_workspace.entering = false;
}

/// Whether the app running inside has work neither saved nor being saved, for the design `uid`
/// (the one it was given, else the one in front): its close and quit prompts ask about it with the
/// design's own changes, and Save saves both.
pub(crate) fn unsaved(app: &SolveApp, uid: u64) -> bool {
    let Some(hosted) = &app.dock_workspace.hosted else { return false };
    let given = hosted.design.design().unwrap_or(app.session.uid);
    given == uid && hosted.host.work().unsaved()
}

/// Whether a save of the app running inside is still under way: quitting waits for it.
pub(crate) fn saving(app: &SolveApp) -> bool {
    app.dock_workspace.hosted.as_ref().is_some_and(|hosted| hosted.host.work().saving())
}

/// The user saved: the app running inside saves its own work too.
pub(crate) fn save_too(app: &mut SolveApp) {
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    let label = hosted.known.label;
    if let Err(reason) = session(&mut hosted.host, |session| session.save()) {
        log::warn!("dock: {label} was not asked to save: {reason}");
        let text = tr!(app, "ui.dock_save_failed", app = label, reason = &reason).to_string();
        app.set_localized_status(text, true);
    }
}

/// What the app inside said about the save SolidCraft asked of it (feature `document`), for the
/// status line: the text and whether it is an error.
fn saved_said(outcome: Result<craft_dock::protocol::SaveOutcome, craft_dock::envelope::Failure>) -> (String, bool) {
    use craft_dock::protocol::SaveOutcome;
    match outcome {
        Ok(SaveOutcome::Saved { path }) => (tr!("ui.dock_saved", app = LABEL, path = &path).to_string(), false),
        Ok(SaveOutcome::Cancelled) => (tr!("ui.dock_save_cancelled", app = LABEL).to_string(), true),
        Err(failure) => (tr!("ui.dock_save_failed", app = LABEL, reason = &failure.to_string()).to_string(), true),
    }
}

/// The window's GPU device, which the other app's frames are drawn with.
pub(crate) fn adopt(app: &mut SolveApp, render_state: &egui_wgpu::RenderState) {
    app.dock_workspace.render_state = Some(render_state.clone());
}

/// Carry out a checked `app.dock.*` command (`v`: the engine's echo of its parameters) and return
/// the reply with what was done filled in.
pub(crate) fn command(app: &mut SolveApp, command: &str, mut v: Value) -> Result<Value, String> {
    match command {
        "app.dock.open" => {
            let which: DockApp = serde_json::from_value(v.get("app").cloned().unwrap_or(Value::Null)).unwrap_or_default();
            let tool_sets: Vec<String> = serde_json::from_value(v.get("tool_sets").cloned().unwrap_or(Value::Null)).unwrap_or_default();
            let program = open(app, which, tool_sets)?;
            if let Some(reply) = v.as_object_mut() {
                reply.insert("running".into(), json!(true));
                reply.insert("program".into(), json!(program));
            }
            Ok(v)
        }
        "app.dock.close" => {
            close(app);
            Ok(v)
        }
        // The window's own move (its menu, the app's ask): its answer, or refusal, comes as an
        // event. A control request waits for it instead (`start_control`).
        "app.dock.undock" | "app.dock.dock" => {
            let Some(hosted) = &mut app.dock_workspace.hosted else {
                return Err(format!("{command}: no app is open inside SolidCraft (app.dock.open first)"));
            };
            let label = hosted.known.label;
            hosted.place(command == "app.dock.dock").map_err(|e| format!("{command}: {label}: {e}"))?;
            Ok(v)
        }
        other => Err(format!("{other}: not a docking command")),
    }
}

/// Start the app inside this window and show its workspace, replacing an app already open.
/// Returns where it was started from (its program, or its page).
fn open(app: &mut SolveApp, which: DockApp, tool_sets: Vec<String>) -> Result<String, String> {
    let known = known(which);
    let state = &mut app.dock_workspace;
    let ctx = state.ctx.clone().ok_or_else(|| "app.dock.open: the window is not up yet".to_owned())?;
    let render_state = state.render_state.clone();
    close(app);
    let config = HostConfig {
        app: app_info(),
        // A first guess; the panel tells the app its real size on the first frame it is shown.
        width: 800,
        height: 600,
        pixels_per_point: ctx.pixels_per_point(),
        dark_mode: ctx.global_style().visuals.dark_mode,
        tool_sets: tool_sets.clone(),
    };
    let wake = move || ctx.request_repaint();
    let (host, from) = Host::start(&known, config, render_state.as_ref(), wake).map_err(|e| format!("app.dock.open: {e}"))?;
    log::info!("dock: started {} from {from}", known.label);
    let state = &mut app.dock_workspace;
    state.hosted = Some(Hosted {
        which,
        known,
        tool_sets,
        host,
        panel: GuestPanel::default(),
        ribbon: GuestPanel::part(Role::Ribbon),
        layer: GuestPanel::part(Role::Layer3d),
        stopped: None,
        design: DesignSharing::default(),
        view: None,
        look: None,
        pressed: Vec::new(),
        copied: None,
        guest_runs: Vec::new(),
        asking: Vec::new(),
        offered_enabled: None,
        panel_at: None,
        in_window: false,
        left_window: None,
        closing: None,
        agents: agents::Agents::default(),
        given_icon: None,
    });
    // The workspace shows once the app has drawn; until then the window stays where it is.
    state.shown = false;
    state.entering = true;
    Ok(from)
}

/// Close the app open inside this window, if any, and show Design again. Dropping the host asks
/// the app to close (it keeps its unsaved changes for recovery) and makes sure it has.
fn close(app: &mut SolveApp) {
    let state = &mut app.dock_workspace;
    state.shown = false;
    state.entering = false;
    if let Some(mut hosted) = state.hosted.take() {
        unanswered(&mut app.delegated, &mut hosted, "was closed");
        if let Some(render_state) = &state.render_state {
            hosted.panel.reset(render_state);
            hosted.ribbon.reset(render_state);
            hosted.layer.reset(render_state);
        }
        hosted.agents.end(&mut app.docked_tools, &mut app.delegated, &format!("{} was closed", hosted.known.label));
        log::info!("dock: closed {}", hosted.known.label);
    }
}

/// Delegate control request `req` (`app.dock.run`, `app.dock.commands`, a move `app.dock.undock` or
/// `app.dock.dock`, with `params`) to the app inside ([`solidcraft_control::Delegations`]), its
/// files kept to `roots` and its params checked at `level`. Answered when the app answers (a move:
/// once it is in its new place).
pub(crate) fn start_control(
    app: &mut SolveApp,
    id: &'static str,
    params: Value,
    roots: Option<Vec<String>>,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    req: &crate::control::ControlRequest,
) -> Result<(), String> {
    let Some(mut hosted) = app.dock_workspace.hosted.take() else {
        return Err(format!("{id}: no app is open inside SolidCraft (app.dock.open first)"));
    };
    let label = hosted.known.label;
    let wake = app.dock_workspace.ctx.clone();
    let mut inside = Inside { host: &mut hosted.host, panel_at: hosted.panel_at };
    let started = delegate::start(app, &mut inside, label, id, params, roots, level, req, wake);
    let result = started.map(|asking| hosted.asking.push(asking));
    app.dock_workspace.hosted = Some(hosted);
    result
}

/// Answer each control request still waiting for the app: it will not answer, as it `why`.
fn unanswered(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted, why: &str) {
    delegate::unanswered(delegated, &mut hosted.asking, hosted.known.label, why);
}

/// Answer the control request waiting for request `req`'s answer, if one is.
fn answer_asking(
    delegated: &mut solidcraft_control::Delegations,
    hosted: &mut Hosted,
    req: u64,
    answer: Result<(&str, Value), craft_dock::envelope::Failure>,
) -> bool {
    delegate::answer(delegated, &mut hosted.asking, hosted.known.label, req, answer)
}

/// Offer the app inside SolidCraft's commands, each enabled as it is now: the app's session is told
/// when that changes, and a new session (a page the app moved to) is told afresh.
fn offer_commands(app: &mut SolveApp) {
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    if !hosted.speaks(craft_dock::commands::COMMANDS) {
        return;
    }
    let serial = hosted.host.serial();
    let enabled: Vec<craft_dock::commands::Enabled> = offered().iter().map(|(spec, _)| enabled_now(spec, &app.session)).collect();
    if hosted.offered_enabled.as_ref() == Some(&(enabled.clone(), serial)) {
        return;
    }
    let catalogue: Vec<craft_dock::commands::CommandSpec> = offered()
        .iter()
        .zip(&enabled)
        .map(|((_, offered), enabled)| craft_dock::commands::CommandSpec { enabled: enabled.clone(), ..offered.clone() })
        .collect();
    hosted.host.with_session(|session| session.set_catalogue(catalogue));
    hosted.offered_enabled = Some((enabled, serial));
}

/// Run the commands of SolidCraft's the app inside asked for, as SolidCraft's own buttons run them,
/// and answer each.
fn run_for_guest(app: &mut SolveApp) {
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    let runs = std::mem::take(&mut hosted.guest_runs);
    for (req, name, params) in runs {
        // The host's side handed on only offered commands; whether one can run is as the session is
        // now, after the runs before it.
        let result = offered()
            .iter()
            .find(|(spec, _)| spec.id == name)
            .ok_or_else(|| craft_dock::commands::unknown(&name))
            .and_then(|(spec, _)| craft_dock::commands::admit(&name, &enabled_now(spec, &app.session)))
            .and_then(|()| app.run(&name, params).map_err(craft_dock::commands::failed));
        let Some(hosted) = &mut app.dock_workspace.hosted else { return };
        if let Err(e) = session(&mut hosted.host, |session| session.answer_run(req, result)) {
            log::warn!("dock: the answer to {}'s run of {name} was not sent: {e}", hosted.known.label);
        }
    }
}

/// How long a frame waits for the app's layer drawn from a moved camera (lock-step) before it shows
/// the newest layer it has.
const LOCKSTEP_WAIT: Duration = Duration::from_millis(30);

/// Every frame, shown or not: keep the window's context (the other app's messages wake it), act on
/// what a hidden app sent (it may have stopped), and give it what changed.
pub(crate) fn frame(app: &mut SolveApp, ctx: &egui::Context) {
    let state = &mut app.dock_workspace;
    if state.ctx.is_none() {
        state.ctx = Some(ctx.clone());
    }
    // Back from a window of its own: docked, its workspace shows again with it inside; its window
    // closed, it is kept, hidden, and the window stays in its own workspace until the user
    // chooses the app's again (never an empty panel); stopped there, it is closed.
    match state.hosted.as_mut().and_then(|hosted| hosted.left_window.take()) {
        Some(LeftWindow::Docked) => state.shown = true,
        Some(LeftWindow::Kept) => {
            state.shown = false;
            let text = tr!(app, "ui.dock_window_kept", app = LABEL).to_string();
            app.set_localized_status(text, false);
        }
        Some(LeftWindow::Stopped) => {
            close(app);
            let text = tr!(app, "ui.dock_window_closed", app = LABEL).to_string();
            app.set_localized_status(text, false);
        }
        None => {}
    }
    let state = &mut app.dock_workspace;
    if let Some(hosted) = &mut state.hosted {
        hosted.in_window = hosted.host.is_undocked();
    }
    // Chosen while it started: its workspace shows once it is ready, or the user hears why not.
    if state.entering
        && let Some(hosted) = &state.hosted
    {
        if hosted.host.is_ready() {
            state.entering = false;
            state.shown = true;
        } else if let Some(reason) = hosted.stopped.clone() {
            state.entering = false;
            let text = tr!(app, "ui.dock_stopped", app = LABEL, reason = &reason).to_string();
            app.set_localized_status(text, true);
        }
    }
    keep_icon(app);
    loading(app, ctx);
    let state = &mut app.dock_workspace;
    // The app shows its panel only while its workspace shows it; over Design it draws only the
    // layer. While it is chosen and starting it draws its panel too, placed but not shown yet
    // ([`place_entering`]), so its workspace shows its first frame.
    let shown = state.in_view();
    let drawing = shown || state.entering;
    if let Some(hosted) = &mut state.hosted {
        // What the user copied in the app is on this window's clipboard, as its own copies are.
        if let Some(text) = hosted.copied.take() {
            ctx.copy_text(text);
        }
        // Undocked, it shows in its own window: the host says nothing about its surfaces.
        if !hosted.host.is_undocked() {
            hosted.host.set_shown(drawing);
        }
        // With its panel hidden the app still runs its passes when it asks, drawing nothing, so it
        // keeps up with the design and the view; on show its first frame is current.
        if !shown && ctx.input(|input| input.viewport().visible()) != Some(false) {
            hosted.host.begin_frame();
        }
    }
    let said = std::mem::take(&mut state.said);
    share_view(app);
    offer_commands(app);
    run_for_guest(app);
    if let Some(hosted) = &mut app.dock_workspace.hosted {
        let mut inside = Inside { host: &mut hosted.host, panel_at: hosted.panel_at };
        delegate::cancel_stopped(&mut app.delegated, &mut hosted.asking, &mut inside, hosted.known.label, ctx);
    }
    share_look_and_keys(app);
    press_for_guest(app);
    if !shown {
        share_design(app, false);
    }
    tell(app, said);
    let state = &mut app.dock_workspace;
    if !state.in_view()
        && let Some(hosted) = &mut state.hosted
    {
        let said = take_events(&mut app.delegated, hosted);
        tell(app, said);
    }
    // The app's tools for SolidCraft's agents: their calls go out, and an app that stopped takes
    // its tools with it.
    if let Some(hosted) = &mut app.dock_workspace.hosted {
        match &hosted.stopped {
            Some(reason) => hosted.agents.end(&mut app.docked_tools, &mut app.delegated, reason),
            None => {
                let (agents, registry, delegated) = (&mut hosted.agents, &mut app.docked_tools, &mut app.delegated);
                hosted.host.with_session(|session| agents.sync(session, registry, delegated, ctx));
            }
        }
    }
}

/// The workspace's icon in the switcher and the menu: the app's own, as it last gave it (kept in
/// the preferences), or [`ICON`] before it ever has.
pub(crate) fn icon(app: &SolveApp) -> &'static str {
    if app.dock_workspace.icon_drawn { PICTURE } else { ICON }
}

/// Draw the icon the app's session gave, and keep it for when SolidCraft starts again; at start,
/// draw the one kept.
fn keep_icon(app: &mut SolveApp) {
    let given = app.dock_workspace.hosted.as_mut().and_then(|hosted| hosted.given_icon.take());
    if let Some(asset) = given {
        if asset.media_type != craft_dock::session::SVG {
            log::warn!("dock: {LABEL}'s icon is {}, not an SVG: it is not shown", asset.media_type);
        } else if app.preferences.dock_icons.get(LABEL) != Some(&asset.text) {
            app.preferences.dock_icons.insert(LABEL.to_owned(), asset.text);
            app.dock_workspace.icon_drawn = false;
        }
    }
    if app.dock_workspace.icon_drawn {
        return;
    }
    let Some(svg) = app.preferences.dock_icons.get(LABEL) else { return };
    match crate::ui_kit::icons::set_picture(PICTURE, svg) {
        Ok(()) => app.dock_workspace.icon_drawn = true,
        Err(e) => {
            log::warn!("dock: {LABEL}'s icon is not shown: {e}");
            app.preferences.dock_icons.remove(LABEL);
        }
    }
}

/// While the user's choice of the workspace waits for the app: a card under the workspace switcher
/// that says how far the app is ("Loading FieldCraft… 42%" from its page's load in the browser,
/// "Starting FieldCraft…" from a process), with its progress and Cancel, which leaves the window
/// where it is.
fn loading(app: &mut SolveApp, ctx: &egui::Context) {
    let state = &app.dock_workspace;
    let Some(hosted) = state.hosted.as_ref().filter(|_| state.entering) else { return };
    let loaded = hosted.host.loading();
    let fraction = loaded.and_then(|loaded| loaded.total.filter(|total| *total > 0).map(|total| (loaded.done as f64 / total as f64).clamp(0.0, 1.0)));
    let text = match fraction {
        Some(fraction) => tr!(app, "ui.dock_loading", app = LABEL, percent = &format!("{:.0}", fraction * 100.0)).to_string(),
        None => tr!(app, "ui.dock_starting", app = LABEL).to_string(),
    };
    // Under the switcher the user chose it from (as the toolbar placed it last frame), else at the
    // window's corner.
    let t = solidcraft_theme::Tokens::get();
    let below = crate::scenario::rect_of("workspace_switcher")
        .map_or(ctx.content_rect().left_top() + egui::Vec2::splat(t.space_16), |r| r.left_bottom() + egui::vec2(0.0, t.space_8));
    let (closed, action) = crate::ui_kit::Window::new(egui::Id::unique("dock-loading"), icon(app), &switcher_name())
        .cards(1.0)
        .placed(egui::Align2::LEFT_TOP, below)
        .actions("", tr!(app, "ui.cancel"), None)
        .show(ctx, false, |ui| {
            crate::ui_kit::text(ui, &text, crate::ui_kit::Text::Report("dock:loading", false));
            // Without a size to measure against, the bar waits at its start.
            crate::ui_kit::progress(ui, "dock:loading", fraction.unwrap_or(0.0) as f32);
        });
    if closed || action == crate::ui_kit::Action::Cancel {
        app.dock_workspace.entering = false;
        let text = tr!(app, "ui.dock_not_opened", app = LABEL).to_string();
        app.set_localized_status(text, false);
    }
}

/// One view of the design in both apps (feature `view`): the view the user made in the app's
/// viewport becomes SolidCraft's, then SolidCraft's goes to the app, which shows it when its
/// workspace takes over and draws its layer in its style. The session sends only a changed view,
/// and never the one it took back.
fn share_view(app: &mut SolveApp) {
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    if let Some(view) = hosted.view.take() {
        take_view(app, view);
    }
    let view = view_of(app);
    if let Some(hosted) = &mut app.dock_workspace.hosted {
        hosted.host.with_session(|session| session.set_view(view));
    }
}

/// SolidCraft's look for the app inside to take as its own (feature `look`), built again only when
/// what it is made from changed or the app's session is new; and its keys for the actions both apps
/// have (feature `keys`), which the session sends only when they changed.
fn share_look_and_keys(app: &mut SolveApp) {
    // Once the app has said hello: before, it is not known whether it takes them.
    if !app.dock_workspace.hosted.as_mut().is_some_and(|hosted| hosted.host.with_session(|session| session.is_connected()).unwrap_or(false)) {
        return;
    }
    let bindings = bindings_of(app);
    let kept = crate::keymap::kept_while_docked(app);
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    hosted.host.with_session(|session| session.set_keys(&bindings));
    hosted.host.keep_keys(kept);
    let now = (look_now(), hosted.host.serial());
    if hosted.look != Some(now) {
        let look = look_of(now.0);
        hosted.host.with_session(|session| session.set_look(&look));
        hosted.look = Some(now);
    }
}

/// The actions the app asked for with a key pressed in it (`keys.pressed`), each run as if its key
/// were pressed in this window: the key goes into a later frame's input, where SolidCraft keeps it.
/// Only the actions whose commands SolidCraft owns.
fn press_for_guest(app: &mut SolveApp) {
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    for action in std::mem::take(&mut hosted.pressed) {
        press_as_own(app, &action);
    }
}

/// What the app's answers say, for the status line: the text and whether it is an error.
type Said = Vec<(String, bool)>;

/// Put what the app said in the status line.
fn tell(app: &mut SolveApp, said: Said) {
    for (text, error) in said {
        app.set_localized_status(text, error);
    }
}

/// Keep what the app said for the next frame's status line (said while drawing the view).
fn tell_later(state: &mut State, said: Said) {
    state.said.extend(said);
}

fn take_events(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted) -> Said {
    let mut said = Vec::new();
    let events = hosted.host.poll();
    handle_events(delegated, hosted, &mut said, events);
    said
}

/// How the app left a window of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftWindow {
    /// Docked back into SolidCraft.
    Docked,
    /// Its window was closed: it is kept, docked again and hidden.
    Kept,
    /// It stopped in its window: it is gone.
    Stopped,
}

/// A move of the app's into a window of its own or back is done (`result`): the control request
/// that asked for it hears, or the user hears why it failed.
fn moved(
    delegated: &mut solidcraft_control::Delegations,
    hosted: &mut Hosted,
    said: &mut Said,
    req: u64,
    result: Result<(), craft_dock::envelope::Failure>,
) {
    let label = hosted.known.label;
    if delegate::waits(&hosted.asking, req) {
        let undocked = hosted.host.is_undocked();
        answer_asking(delegated, hosted, req, result.map(|()| ("undocked", json!(undocked))));
    } else if let Err(failure) = result {
        log::warn!("dock: {label} did not move: {failure}");
        said.push((tr!("ui.dock_move_failed", app = label, reason = &failure.to_string()).to_string(), true));
    }
}

/// Handle what the app sent ([`Host::poll`]'s events), adding what it says for the status line to
/// `said`, and answering the control requests its answers complete.
fn handle_events(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted, said: &mut Said, events: Vec<HostEvent>) {
    let label = hosted.known.label;
    for event in events {
        match event {
            HostEvent::Connected { app, tool_sets } => {
                log::info!("dock: {app} is running inside SolidCraft");
                hosted.given_icon = app.icon.clone();
                let agents = &mut hosted.agents;
                hosted.host.with_session(|session| agents.connected(session, app));
                // Every one of its workspaces, shown as one (its tabs in one row), unless the opener
                // chose (`app.dock.open {tool_sets}`).
                if hosted.tool_sets.is_empty() && !tool_sets.is_empty() {
                    hosted.tool_sets = tool_sets.iter().map(|set| set.id.clone()).collect();
                    let shown = hosted.tool_sets.clone();
                    hosted.host.with_session(|session| session.set_tool_sets(shown));
                }
            }
            HostEvent::Exited(reason) => {
                log::warn!("dock: {label} stopped: {reason}");
                // Its runs of SolidCraft's commands are not run for nobody.
                hosted.guest_runs.clear();
                unanswered(delegated, hosted, "stopped");
                if hosted.in_window {
                    hosted.left_window = Some(LeftWindow::Stopped);
                }
                hosted.stopped = Some(reason);
            }
            HostEvent::Warning(message) => log::warn!("dock: {message}"),
            HostEvent::View(view) => hosted.view = Some(view),
            HostEvent::LookTaken { result: Err(failure), .. } => log::warn!("dock: {label} kept its own look: {failure}"),
            HostEvent::LookTaken { result: Ok(()), .. } => {}
            HostEvent::KeysTaken { result: Ok(taken), .. } => {
                log::info!("dock: {label} follows SolidCraft's keys for {:?}; not for {:?}", taken.applied, taken.refused)
            }
            HostEvent::KeysTaken { result: Err(failure), .. } => log::warn!("dock: {label} kept its own keys: {failure}"),
            HostEvent::KeyPressed(action) => hosted.pressed.push(action),
            HostEvent::Saved { outcome, .. } => {
                log::info!("dock: {label} answered a save: {outcome:?}");
                said.push(saved_said(outcome));
            }
            HostEvent::Design { result: Err(failure), .. } => {
                log::warn!("dock: {label} could not open the design: {failure}");
                said.push((tr!("ui.dock_design_refused", app = label, reason = &failure.to_string()).to_string(), true));
            }
            HostEvent::Design { result: Ok(()), .. } => log::info!("dock: {label} opened the design"),
            HostEvent::Ran { req, result } => {
                if !answer_asking(delegated, hosted, req, result.map(|value| ("result", value))) {
                    log::warn!("dock: {label} answered command request {req}, which nobody waits for");
                }
            }
            HostEvent::Copied(text) => hosted.copied = Some(text),
            // The user's ask from inside the app, or its own window closed: SolidCraft agrees.
            HostEvent::UndockWanted { docked } => {
                if let Err(e) = hosted.place(docked) {
                    said.push((tr!("ui.dock_move_failed", app = label, reason = &e.to_string()).to_string(), true));
                }
            }
            // The user closed the app's window of its own: the app is kept, hidden (the session docks
            // it back, or keeps a page's state for the next), and the window stays in its own
            // workspace.
            HostEvent::UndockClosed { docking } => {
                hosted.closing = docking;
                hosted.left_window = Some(LeftWindow::Kept);
            }
            // The move back of a closed window's app shows nothing; it says only a refusal.
            HostEvent::Docked { req, result } if hosted.closing == Some(req) => {
                hosted.closing = None;
                if let Err(failure) = result {
                    said.push((tr!("ui.dock_move_failed", app = label, reason = &failure.to_string()).to_string(), true));
                }
            }
            // The answer to a control request's move completes its reply; one the window made itself
            // says only a refusal.
            HostEvent::Docked { req, result } => {
                if result.is_ok() {
                    hosted.left_window = Some(LeftWindow::Docked);
                }
                moved(delegated, hosted, said, req, result);
            }
            HostEvent::Undocked { req, result } => moved(delegated, hosted, said, req, result),
            HostEvent::Catalogue { req, result } => {
                if !answer_asking(delegated, hosted, req, result.map(|catalogue| ("commands", json!(catalogue.commands)))) {
                    log::warn!("dock: {label} sent its catalogue for request {req}, which nobody waits for");
                }
            }
            // A control request's progress goes to it: an `app.dock.run`'s, or an agent's tool call's.
            HostEvent::Progress(progress) => {
                if let Some(progress) = delegate::progress(delegated, &hosted.asking, progress) {
                    hosted.agents.progress(delegated, progress);
                }
            }
            HostEvent::RunRequested { req, name, params, origin } => {
                log::info!("dock: {label} runs {name} ({origin:?})");
                hosted.guest_runs.push((req, name, params));
            }
            // A run still waiting is not run; one run already was answered then.
            HostEvent::RunCancelled(req) => {
                if let Some(index) = hosted.guest_runs.iter().position(|(waiting, ..)| *waiting == req) {
                    hosted.guest_runs.remove(index);
                    if let Err(e) = session(&mut hosted.host, |session| session.answer_run(req, Err(craft_dock::envelope::Failure::cancelled()))) {
                        log::warn!("dock: {label}'s cancelled run was not answered: {e}");
                    }
                }
            }
            HostEvent::McpTools { result, .. } => hosted.agents.listed(result),
            HostEvent::McpToolsChanged => {
                let agents = &mut hosted.agents;
                hosted.host.with_session(|session| agents.list(session));
            }
            HostEvent::McpCalled { req, result } => hosted.agents.called(delegated, req, result),
            // The app's unsaved work is the session's to count: its own panel shows it.
            // The app having drawn is read where the workspace waits for it (`frame`).
            HostEvent::Frame | HostEvent::Drawn | HostEvent::ToolSetsChanged(_) | HostEvent::Modified(_) | HostEvent::CommandsChanged { .. } => {}
        }
    }
}

/// The workspace's ribbon, beside the switcher: FieldCraft's own, which SolidCraft places there, and
/// at its right end the way into a window of its own (feature `undock`).
/// The app's ribbon section in the ribbon card's `rect`, and the undock button's place at its end
/// when the app can have a window of its own.
fn ribbon_rects(app: &SolveApp, rect: egui::Rect) -> (egui::Rect, Option<egui::Rect>) {
    if !undockable(app) {
        return (rect, None);
    }
    let t = solidcraft_theme::Tokens::get();
    let at = egui::Rect::from_center_size(
        egui::pos2(rect.right() - t.space_8 - t.control_height / 2.0, rect.center().y),
        egui::Vec2::splat(t.control_height),
    );
    (egui::Rect::from_min_max(rect.min, egui::pos2(at.left() - t.space_8, rect.max.y)), Some(at))
}

/// While the workspace is chosen and the app starts: its panel placed over `ui`'s area (where
/// Design's view is) and its ribbon in the ribbon card's `ribbon`, drawing there but shown
/// nowhere, so the workspace shows on the app's first frame of both.
pub(crate) fn place_entering(app: &mut SolveApp, ui: &mut egui::Ui, ribbon: Option<egui::Rect>) {
    if !app.dock_workspace.entering {
        return;
    }
    let ribbon = ribbon.map(|rect| ribbon_rects(app, rect).0);
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    match ribbon {
        Some(rect) => {
            if hosted.host.with_session(|session| session.offers(Role::Ribbon)).unwrap_or(false) {
                let child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace-ribbon").max_rect(rect));
                hosted.ribbon.place(&child, &mut hosted.host);
            }
        }
        None => {
            let child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace").max_rect(ui.max_rect()));
            hosted.panel.place(&child, &mut hosted.host);
        }
    }
}

pub(crate) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
    let (rect, undock_at) = ribbon_rects(app, rect);
    let state = &mut app.dock_workspace;
    let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
    let label = hosted.known.label;
    let t = solidcraft_theme::Tokens::get();
    let mut chosen = None;
    if let Some(at) = undock_at {
        let undock = crate::ui_kit::icon_button_at(ui, at, "window_other", tr!("cmd.app.dock.undock"));
        crate::scenario::publish_target("dock:undock", undock.rect);
        // Run in the click's own frame: a browser opens a window only within its activation.
        if undock.clicked() {
            chosen = Some(("app.dock.undock", json!({})));
        }
    }
    state.ribbon_at = Some(rect);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace-ribbon").max_rect(rect));
    child.set_clip_rect(child.clip_rect().intersect(rect));
    if hosted.host.with_session(|session| session.offers(Role::Ribbon)).unwrap_or(false) {
        // FieldCraft's ribbon, drawn there by FieldCraft: its tabs and buttons.
        hosted.ribbon.show(&mut child, &mut hosted.host, render_state, &[]);
    } else {
        // A FieldCraft that cannot draw its ribbon on its own keeps it in its panel; this card only
        // gives the way out.
        let mut inner = child.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(t.space_8, 0.0))));
        inner.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::ui_kit::button(ui, tr!("ui.dock_close", app = label), crate::ui_kit::Button::Small).clicked() {
                chosen = Some(("app.dock.close", json!({})));
            }
        });
    }
    run_chosen(app, chosen);
}

/// A design as given to the app: the app's session it was given in (a new one, on a page the app
/// moved to, is given it again), the design's own session, revision, file and whether it had
/// unsaved changes.
type DesignKey = (u64, u64, u64, Option<String>, bool);

/// How long a design changed in another workspace holds still before it goes to the app, so the app
/// keeps up while the user works without a copy written for every step of an edit.
const DESIGN_SETTLE: Duration = Duration::from_millis(500);

/// The design given to the app inside (feature `design`), and a change waiting for the user to
/// pause.
#[derive(Default)]
struct DesignSharing {
    given: Option<DesignKey>,
    pending: Option<(DesignKey, web_time::Instant)>,
    /// The design being written for the app, the newest change taken while it is cancelled, and
    /// the bodies the last design was written with (away while a worker writes one).
    writing: Option<DesignWriting>,
    next: Option<DesignSnapshot>,
    encodings: Option<solidcraft_engine::io::BodyEncodings>,
}

impl DesignSharing {
    /// Whether the design as `key` goes to the app now: it changed since it was given and, unless
    /// `now` (its workspace shows), has held still [`DESIGN_SETTLE`]; `ctx` is woken to look again.
    fn due(&mut self, key: &DesignKey, now: bool, ctx: Option<&egui::Context>) -> bool {
        if self.given.as_ref() == Some(key) {
            self.pending = None;
            return false;
        }
        if !now {
            let since = match &self.pending {
                Some((pending, since)) if pending == key => *since,
                _ => {
                    self.pending = Some((key.clone(), web_time::Instant::now()));
                    if let Some(ctx) = ctx {
                        ctx.request_repaint_after(DESIGN_SETTLE);
                    }
                    return false;
                }
            };
            if since.elapsed() < DESIGN_SETTLE {
                return false;
            }
        }
        self.pending = None;
        true
    }

    /// The design's session (`SolveSession::uid`) last given, if any.
    fn design(&self) -> Option<u64> {
        self.given.as_ref().map(|key| key.1)
    }
}

/// Give the design open in SolidCraft to the app as its geometry, when it changed since it was last
/// given (feature `design`): at once while its workspace shows (`now`), else once the user pauses.
/// The design's file as SolidCraft would save it now, with its name as its tab shows it, and where
/// it is saved when that file holds it (no unsaved changes).
fn share_design(app: &mut SolveApp, now: bool) {
    deliver_design(app);
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    if !hosted.speaks(craft_dock::protocol::DESIGN) {
        return;
    }
    let s = &app.session;
    let key: DesignKey = (hosted.host.serial(), s.uid, s.revision, s.path.clone(), s.is_dirty());
    let ctx = app.dock_workspace.ctx.clone();
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    if !hosted.design.due(&key, now, ctx.as_ref()) {
        return;
    }
    // On the window's thread only what the design is now (its document and its model, shared with
    // the session); the container is written by a job ([`DesignWriting`]).
    let taken = web_time::Instant::now();
    let parts = app.session.app_container();
    let name = crate::documents::tab_name(app, &app.session);
    let kept = app.session.path.clone().filter(|_| !key.4);
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    hosted.design.given = Some(key.clone());
    let snapshot = DesignSnapshot { key, name, kept, taken, parts: parts.map_err(|e| e.to_string()) };
    // The newest wins: one being written is cancelled, and this one written once it has stopped.
    if let Some(encodings) = hosted.design.writing.as_mut().and_then(DesignWriting::cancel) {
        hosted.design.encodings = Some(encodings);
    }
    hosted.design.next = Some(snapshot);
    deliver_design(app);
}

/// The design as it was when it changed, for a job to write ([`DesignWriting`]).
struct DesignSnapshot {
    key: DesignKey,
    name: String,
    kept: Option<String>,
    /// When the window took it: how long that took is the window's.
    taken: web_time::Instant,
    parts: Result<solidcraft_engine::AppContainer, String>,
}

/// How long one slice of a design's writing runs on the window's thread when it runs there: 4-8 ms
/// leave a 60 Hz frame (16.7 ms) the rest for SolidCraft's own drawing. On a worker, how often it
/// looks whether it was cancelled.
const DESIGN_SLICE: Duration = Duration::from_millis(6);

/// A design being written for the app: what it is, how long the window spent on it, and its job.
struct DesignWriting {
    key: DesignKey,
    name: String,
    kept: Option<String>,
    began: web_time::Instant,
    /// The window's own time on it (taking it, and every slice run here), its longest slice and
    /// the longest frame SolidCraft drew while it was written, in milliseconds.
    window_ms: f64,
    longest_slice_ms: f64,
    longest_frame_ms: f64,
    /// Its longest step, wherever it ran, and the stage it was of.
    longest_step: Longest,
    job: DesignJob,
}

/// The longest step of a design's job so far, in milliseconds, and its stage
/// ([`solidcraft_engine::io::LiveDesign::step`]).
#[derive(Clone, Copy, Default)]
struct Longest(f64, &'static str);

impl Longest {
    /// Run `job` while there is time before `until`, timing each step into this.
    fn step(&mut self, job: &mut solidcraft_engine::io::LiveDesign, until: web_time::Instant) -> Option<Result<Vec<u8>, String>> {
        let mut last = web_time::Instant::now();
        let mut timed = *self;
        let mut took = |ran: &'static str| {
            let now = web_time::Instant::now();
            let ms = now.duration_since(last).as_secs_f64() * 1000.0;
            if ms > timed.0 {
                timed = Longest(ms, ran);
            }
            last = now;
            now
        };
        let bytes = job.step(&mut |ran| took(ran) < until);
        took("finish");
        *self = timed;
        bytes.map(|bytes| bytes.map_err(|e| e.to_string()))
    }
}

/// Where a design's job runs: on a worker to its end, or here a slice at a time (a page in the
/// browser gives Rust no thread of its own). The job is the same.
enum DesignJob {
    Here(Box<solidcraft_engine::io::LiveDesign>),
    Worker {
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        done: std::sync::mpsc::Receiver<(Option<Result<Vec<u8>, String>>, solidcraft_engine::io::BodyEncodings, Longest)>,
    },
    /// Cancelled here, or its design could not be taken: nothing to wait for.
    Stopped,
}

impl DesignWriting {
    /// Begin writing `snapshot` with the last design's `encodings`, on a worker when one starts,
    /// else here; `ctx` is woken when it is done.
    fn begin(
        snapshot: DesignSnapshot,
        encodings: solidcraft_engine::io::BodyEncodings,
        ctx: Option<egui::Context>,
    ) -> (Self, Option<solidcraft_engine::io::BodyEncodings>) {
        let DesignSnapshot { key, name, kept, taken, parts } = snapshot;
        let window_ms = taken.elapsed().as_secs_f64() * 1000.0;
        let began = web_time::Instant::now();
        let writing = |job| DesignWriting {
            key: key.clone(),
            name: name.clone(),
            kept: kept.clone(),
            began,
            window_ms,
            longest_slice_ms: 0.0,
            longest_frame_ms: 0.0,
            longest_step: Longest::default(),
            job,
        };
        let container = match parts {
            Ok(container) => container,
            Err(reason) => {
                log::warn!("dock: the design could not be taken for the app: {reason}");
                return (writing(DesignJob::Stopped), Some(encodings));
            }
        };
        // A refused thread drops what it was given, so the job is kept where both sides reach it.
        let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(container.job(encodings))));
        let take = |slot: &std::sync::Mutex<Option<solidcraft_engine::io::LiveDesign>>| {
            slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, done) = std::sync::mpsc::channel();
        let (theirs, stop) = (slot.clone(), cancel.clone());
        let started = crate::worker::spawn("dock-design", move || {
            let Some(mut job) = take(&theirs) else { return };
            let mut longest = Longest::default();
            let bytes = loop {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break None;
                }
                if let Some(bytes) = longest.step(&mut job, web_time::Instant::now() + DESIGN_SLICE) {
                    break Some(bytes);
                }
            };
            let _ = tx.send((bytes, job.into_encodings(), longest));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        match started {
            Ok(()) => (writing(DesignJob::Worker { cancel, done }), None),
            Err(_) => match take(&slot) {
                Some(job) => (writing(DesignJob::Here(Box::new(job))), None),
                None => (writing(DesignJob::Stopped), None),
            },
        }
    }

    /// Stop writing: a worker stops at its next look (and gives its encodings back then), a job
    /// here at once, its encodings returned.
    fn cancel(&mut self) -> Option<solidcraft_engine::io::BodyEncodings> {
        match std::mem::replace(&mut self.job, DesignJob::Stopped) {
            DesignJob::Here(job) => Some((*job).into_encodings()),
            DesignJob::Worker { cancel, done } => {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.job = DesignJob::Worker { cancel, done };
                None
            }
            DesignJob::Stopped => None,
        }
    }
}

/// Write on the design being written for the app (a slice of it, when it is written here), and
/// give it to the app once written, unless a newer one waits: then that one is written instead.
fn deliver_design(app: &mut SolveApp) {
    let frame_ms = app.frame_ms;
    let ctx = app.dock_workspace.ctx.clone();
    let Some(hosted) = &mut app.dock_workspace.hosted else { return };
    let sharing = &mut hosted.design;
    // What the job ended with, once it has: the bytes (`None` when cancelled) and the encodings.
    let mut ended: Option<(Option<Result<Vec<u8>, String>>, Option<solidcraft_engine::io::BodyEncodings>)> = None;
    if let Some(writing) = &mut sharing.writing {
        writing.longest_frame_ms = writing.longest_frame_ms.max(frame_ms);
        match &mut writing.job {
            DesignJob::Here(job) => {
                let start = web_time::Instant::now();
                let bytes = writing.longest_step.step(job, start + DESIGN_SLICE);
                let slice_ms = start.elapsed().as_secs_f64() * 1000.0;
                writing.window_ms += slice_ms;
                writing.longest_slice_ms = writing.longest_slice_ms.max(slice_ms);
                match bytes {
                    Some(bytes) => {
                        let DesignJob::Here(job) = std::mem::replace(&mut writing.job, DesignJob::Stopped) else { return };
                        ended = Some((Some(bytes), Some((*job).into_encodings())));
                    }
                    None => {
                        if let Some(ctx) = &ctx {
                            ctx.request_repaint();
                        }
                    }
                }
            }
            DesignJob::Worker { done, .. } => match done.try_recv() {
                Ok((bytes, encodings, longest)) => {
                    writing.longest_step = longest;
                    ended = Some((bytes, Some(encodings)));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => ended = Some((Some(Err("the worker writing it stopped".to_owned())), None)),
            },
            DesignJob::Stopped => ended = Some((None, None)),
        }
    }
    let delivered = match ended {
        Some((bytes, encodings)) => {
            if let Some(encodings) = encodings {
                sharing.encodings = Some(encodings);
            }
            sharing.writing.take().map(|writing| (writing, bytes))
        }
        None => None,
    };
    // The next design begins once nothing is written, with the encodings the last one left (a
    // worker that gave none back leaves none).
    if sharing.writing.is_none()
        && let Some(next) = sharing.next.take()
    {
        let (writing, back) = DesignWriting::begin(next, sharing.encodings.take().unwrap_or_default(), ctx.clone());
        sharing.encodings = back;
        sharing.writing = Some(writing);
        // An idle page draws no frame: the job written here needs the next one.
        if let Some(ctx) = &ctx {
            ctx.request_repaint();
        }
    }
    let Some((writing, Some(bytes))) = delivered else { return };
    // A newer design is written now: this one, overtaken, goes nowhere.
    if sharing.writing.is_some() {
        return;
    }
    let DesignWriting { key, name, kept, began, window_ms, longest_slice_ms, longest_frame_ms, longest_step: Longest(step_ms, stage), .. } = writing;
    if let Ok(bytes) = &bytes {
        log::info!(
            "dock: the design written for the app in {:.0} ms: {} bytes; the window spent {window_ms:.0} ms on it, its longest slice {longest_slice_ms:.1} ms; the longest frame meanwhile {longest_frame_ms:.1} ms; its longest step {step_ms:.1} ms ({stage})",
            began.elapsed().as_secs_f64() * 1000.0,
            bytes.len()
        );
    }
    let label = hosted.known.label;
    let design = craft_dock::DesignId(key.1);
    let given = bytes.and_then(|bytes| session(&mut hosted.host, |session| session.set_design(design, &name, &bytes, kept, Vec::new())));
    if let Err(reason) = given {
        log::warn!("dock: the design was not given to {label}: {reason}");
        let text = tr!(app, "ui.dock_design_refused", app = label, reason = &reason).to_string();
        app.set_localized_status(text, true);
    }
}

/// SolidCraft's view as the protocol carries it: the camera as drawn (the projection the view is
/// drawn with, not the camera's stored angle), the visual style and the grid, in millimetres.
fn view_of(app: &SolveApp) -> ViewState {
    let cam = &app.cam;
    let plane = app.viewport.grid_plane.lock().map_or(solidcraft_engine::view::GridPlane::Ground, |plane| *plane);
    let fov = if app.perspective_view() { app.view_fov() } else { 0.0 };
    // The box the picture keeps in view: its far plane, where the grid fades out, follows.
    let b = crate::viewport::picture_bounds(app);
    let bounds = (!b.is_empty() && b.min.is_finite() && b.max.is_finite()).then_some([[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]]);
    ViewState {
        target: [cam.target.x, cam.target.y, cam.target.z],
        yaw: cam.yaw,
        pitch: cam.pitch,
        roll: cam.roll,
        distance: cam.distance,
        fov,
        up: match cam.up {
            solidcraft_viewport::UpAxis::Z => UpAxis::Z,
            solidcraft_viewport::UpAxis::Y => UpAxis::Y,
        },
        style: match app.ui.visual_style {
            1 => VisualStyle::Shaded,
            2 => VisualStyle::Wireframe,
            3 => VisualStyle::ShadedWithHiddenEdges,
            _ => VisualStyle::ShadedWithEdges,
        },
        grid: Grid {
            shown: app.ui.show_grid,
            plane: match plane {
                solidcraft_engine::view::GridPlane::Ground => GridPlane::Ground,
                solidcraft_engine::view::GridPlane::Xz => GridPlane::Xz,
                solidcraft_engine::view::GridPlane::Yz => GridPlane::Yz,
            },
            follows_view: app.preferences.grid_follows_view,
            bounds,
        },
        unit: MILLIMETRE,
    }
}

/// Take the view the user made in the app's viewport as SolidCraft's own. The perspective angle
/// stays SolidCraft's preference; the projection follows. The up axis stays the design's.
fn take_view(app: &mut SolveApp, view: ViewState) {
    let k = view.unit / MILLIMETRE;
    if !(k.is_finite() && k > 0.0) {
        return;
    }
    let [x, y, z] = view.target;
    app.cam.target = cad_values::Vec3::new(x * k, y * k, z * k);
    app.cam.yaw = view.yaw;
    app.cam.pitch = view.pitch;
    app.cam.roll = view.roll;
    app.cam.distance = view.distance * k;
    app.ui.perspective = view.fov > 0.0;
    app.ui.visual_style = match view.style {
        VisualStyle::ShadedWithEdges => 0,
        VisualStyle::Shaded => 1,
        VisualStyle::Wireframe => 2,
        VisualStyle::ShadedWithHiddenEdges => 3,
    };
    app.ui.show_grid = view.grid.shown;
}

/// Metres per millimetre: SolidCraft's designs and camera are in millimetres.
const MILLIMETRE: f64 = 0.001;

/// Lay the app's 3D layer over SolidCraft's own view (its results on the design), after the view is
/// drawn. Call every frame the 3D view is shown and [`active`] is not.
pub fn layer(app: &mut SolveApp, ui: &egui::Ui) {
    let Some(rect) = app.viewport.rect.filter(|rect| rect.is_positive() && rect.is_finite()) else { return };
    let aspect = f64::from(rect.width()) / f64::from(rect.height()).max(1.0);
    // The camera the view is drawn with: its angle is the perspective preference's, which the
    // stored camera's need not be.
    let cam = crate::viewport::drawn_camera(app);
    let (near, far) = cam.clip(crate::viewport::scene_radius(app));
    // Where the app may put its legend: the view less SolidCraft's floating cards and controls.
    let free = crate::viewport_layout::free_rect(rect, &crate::shell::covered_rects(app)).shrink(8.0);
    let clear =
        (free.is_positive() && rect.contains_rect(free)).then(|| [free.left() - rect.left(), free.top() - rect.top(), free.width(), free.height()]);
    let camera = craft_dock::protocol::Camera {
        // The session numbers each camera it sends.
        serial: 0,
        view: cam.view().to_f32(),
        projection: cam.proj(aspect, near, far).to_f32(),
        reversed_z: false,
        clear,
    };
    let shown = app.session.uid;
    let state = &mut app.dock_workspace;
    let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
    if hosted.stopped.is_some() || hosted.host.is_undocked() || !hosted.host.with_session(|session| session.offers(Role::Layer3d)).unwrap_or(false) {
        return;
    }
    // The app's results belong to the design it was given: laid over another tab's design they
    // would sit on parts they were never solved on.
    if hosted.design.design() != Some(shown) {
        return;
    }
    let events = hosted.layer.show_layer_from(ui, &mut hosted.host, render_state, rect, camera, LOCKSTEP_WAIT);
    let mut said = Vec::new();
    handle_events(&mut app.delegated, hosted, &mut said, events);
    tell_later(&mut app.dock_workspace, said);
}

/// Fill the viewport with the other app, below the ribbon. Call every frame while [`active`].
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    share_design(app, true);
    // The app takes the area Design's view takes, under the floating ribbon, so one camera draws
    // one picture in both; what it draws over its view keeps to the part SolidCraft's cards and
    // controls leave uncovered (`surface.resize`'s `clear`).
    let rect = ui.max_rect();
    app.viewport.rect = Some(rect);
    let covered = crate::shell::covered_rects(app);
    let clear = uncovered(rect, &covered);
    app.dock_workspace.panel_at = Some(rect);
    app.dock_workspace.pixels_per_point = ui.ctx().pixels_per_point();
    let state = &mut app.dock_workspace;
    let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
    hosted.host.with_session(|session| session.set_clear(clear));
    let said = take_events(&mut app.delegated, hosted);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace").max_rect(rect));
    let ui = &mut child;
    let Some(reason) = hosted.stopped.clone() else {
        let window = ui.ctx().input(|input| input.viewport().inner_rect);
        // The window system places windows in its own points, egui's times the zoom.
        let zoom = ui.ctx().zoom_factor();
        hosted.panel_at = window.map(|window| {
            let at = rect.translate(window.min.to_vec2());
            egui::Rect::from_min_max((at.min.to_vec2() * zoom).to_pos2(), (at.max.to_vec2() * zoom).to_pos2())
        });
        if hosted.host.panel_current() {
            hosted.panel.show(ui, &mut hosted.host, render_state, &covered);
        } else {
            // Until the app has drawn since its workspace showed, its last frame is from before
            // (another design, another view): SolidCraft's own view stands in, the same picture.
            hosted.panel.place(ui, &mut hosted.host);
            crate::viewport::show(app, ui);
        }
        tell(app, said);
        return;
    };
    let label = hosted.known.label;
    let again = json!({"app": hosted.which, "tool_sets": hosted.tool_sets});
    let mut chosen = None;
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 3.0);
        ui.label(tr!("ui.dock_stopped", app = label, reason = &reason));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if crate::ui_kit::button(ui, tr!("ui.dock_restart", app = label), crate::ui_kit::Button::Primary).clicked() {
                chosen = Some(("app.dock.open", again));
            }
            if crate::ui_kit::button(ui, tr!("ui.dock_close", app = label), crate::ui_kit::Button::Normal).clicked() {
                chosen = Some(("app.dock.close", json!({})));
            }
        });
    });
    tell(app, said);
    run_chosen(app, chosen);
}

/// The part of `rect` that `covered` leaves free, `[x, y, width, height]` from `rect`'s corner, as
/// `surface.resize` carries it; `None` when nothing covers it (or nothing is left).
fn uncovered(rect: egui::Rect, covered: &[egui::Rect]) -> Option<[f32; 4]> {
    let free = crate::viewport_layout::free_rect(rect, covered);
    (free != rect && free.is_positive() && rect.contains_rect(free))
        .then(|| [free.left() - rect.left(), free.top() - rect.top(), free.width(), free.height()])
}

/// Run what a button chose, through the command, so a click and an agent take one path.
fn run_chosen(app: &mut SolveApp, chosen: Option<(&str, Value)>) {
    if let Some((command, params)) = chosen
        && let Err(error) = app.run(command, params)
    {
        app.set_status(error, true);
    }
}

/// Control requests delegated to the app inside (`app.dock.run`, `app.dock.commands`), the same
/// on the desktop and the web: only how a request reaches the app differs ([`Inside`]).
mod delegate {
    use std::time::Duration;

    use serde_json::{Value, json};

    use crate::SolveApp;

    /// How a request reaches the app inside: its process on the desktop, its page on the web.
    pub(super) trait Inside {
        fn run(&mut self, run: craft_dock::commands::Run, timeout: Duration) -> Result<u64, String>;
        fn list_commands(&mut self, timeout: Duration) -> Result<u64, String>;
        fn cancel_within(&mut self, req: u64, grace: Duration) -> Result<(), String>;
        /// Move the app into a window of its own, or back (`docked`): `app.dock.undock`,
        /// `app.dock.dock`.
        fn place(&mut self, docked: bool) -> Result<u64, String>;
    }

    /// A control request for the app inside, answered when the app answers.
    pub(super) struct Asking {
        /// Its key in the window's delegated requests.
        key: u64,
        /// The host's request to the app.
        req: u64,
        command: &'static str,
        /// The engine's reply to the request, which the app's answer completes.
        echo: Value,
        /// The level the caller's params were checked at, which the reply names.
        param_check: Option<&'static str>,
    }

    /// How long `app.dock.commands` waits for the inside app's catalogue.
    const LIST_WAIT: Duration = Duration::from_secs(30);

    /// Delegate control request `req` (`id` with `params`) to the app `label` reached through
    /// `inside`, its files kept to `roots` and its params checked at `level`; `wake` wakes the window
    /// when the request is cancelled. Returns what waits for the app's answer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start(
        app: &mut SolveApp,
        inside: &mut dyn Inside,
        label: &str,
        id: &'static str,
        params: Value,
        roots: Option<Vec<String>>,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        req: &crate::control::ControlRequest,
        wake: Option<egui::Context>,
    ) -> Result<Asking, String> {
        // What the engine checks (at the caller's level) and echoes, which the app's answer completes.
        let own = app.session.param_check;
        if let Some(level) = level {
            app.session.param_check = level;
        }
        let echo = app.session.execute(id, &params);
        app.session.param_check = own;
        let echo = echo.map_err(|e| e.to_string())?;
        let asked = match id {
            "app.dock.undock" | "app.dock.dock" => inside.place(id == "app.dock.dock"),
            "app.dock.run" => {
                let run = craft_dock::commands::Run {
                    name: echo.get("command").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    params: echo.get("params").cloned().unwrap_or(Value::Null),
                    // Every control request is an agent's or a script's; SolidCraft counts them as an agent's.
                    origin: Some(craft_dock::commands::Origin::Agent),
                    roots,
                };
                let timeout = params.get("timeout_ms").and_then(Value::as_u64).map(Duration::from_millis);
                inside.run(run, timeout.map_or(solidcraft_control::LONG_WAIT, |t| t.min(solidcraft_control::LONG_WAIT)))
            }
            _ => inside.list_commands(LIST_WAIT),
        };
        let asked = asked.map_err(|e| format!("{id}: {label}: {e}"))?;
        let what = format!("{label}: {}", echo.get("command").and_then(Value::as_str).unwrap_or(id));
        let key = app.delegated.hand(req, what, move || {
            if let Some(ctx) = &wake {
                ctx.request_repaint();
            }
        });
        Ok(Asking { key, req: asked, command: id, echo, param_check: level.map(|level| level.name()) })
    }

    /// Answer the control request in `asking` waiting for request `req`'s answer, if one is: the
    /// engine's reply, completed with what the app `label` answered.
    pub(super) fn answer(
        delegated: &mut solidcraft_control::Delegations,
        asking: &mut Vec<Asking>,
        label: &str,
        req: u64,
        answer: Result<(&str, Value), craft_dock::envelope::Failure>,
    ) -> bool {
        let Some(index) = asking.iter().position(|asking| asking.req == req) else { return false };
        let Asking { key, command, mut echo, param_check, .. } = asking.remove(index);
        let mut response = match answer {
            Ok((field, value)) => {
                if let Some(fields) = echo.as_object_mut() {
                    fields.insert(field.into(), value);
                }
                json!({"ok": true, "result": echo})
            }
            Err(failure) => json!({"ok": false, "error": format!("{command}: {label}: {failure}"), "failure": failure}),
        };
        if let (Some(level), Some(fields)) = (param_check, response.as_object_mut()) {
            fields.insert("param_check".into(), json!(level));
        }
        delegated.answer(key, response)
    }

    /// Whether a control request in `asking` waits for the app's answer to request `req`.
    pub(super) fn waits(asking: &[Asking], req: u64) -> bool {
        asking.iter().any(|asking| asking.req == req)
    }

    /// The app's progress on a request, for the control request waiting for it; the progress when
    /// none in `asking` waits for it.
    pub(super) fn progress(
        delegated: &mut solidcraft_control::Delegations,
        asking: &[Asking],
        progress: craft_dock::envelope::Progress,
    ) -> Option<craft_dock::envelope::Progress> {
        let Some(asking) = asking.iter().find(|asking| asking.req == progress.req) else { return Some(progress) };
        let craft_dock::envelope::Progress { done, total, message, .. } = progress;
        delegated.report(asking.key, solidcraft_control::Progress { done, total, message });
        None
    }

    /// Answer each control request still waiting for the app `label`: it will not answer, as it
    /// `why`.
    pub(super) fn unanswered(delegated: &mut solidcraft_control::Delegations, asking: &mut Vec<Asking>, label: &str, why: &str) {
        for asking in asking.drain(..) {
            delegated.answer(asking.key, json!({"ok": false, "error": format!("{}: {label} {why}", asking.command)}));
        }
    }

    /// Tell the app to stop each request the control channel or the operations panel cancelled;
    /// one it does not stop within [`craft_dock::session::CANCEL_GRACE`] is answered as cancelled.
    /// A move into the app's own window that is stopped is undone, as one that times out is: the
    /// app is docked back, and the request answered as stopped.
    pub(super) fn cancel_stopped(
        delegated: &mut solidcraft_control::Delegations,
        asking: &mut Vec<Asking>,
        inside: &mut dyn Inside,
        label: &str,
        ctx: &egui::Context,
    ) {
        let mut at = 0;
        while let Some(open) = asking.get(at) {
            if !delegated.take_stop(open.key) {
                at += 1;
                continue;
            }
            match open.command {
                "app.dock.undock" => {
                    let Asking { key, command, .. } = asking.remove(at);
                    let undone = inside.place(true).map_or_else(|e| format!("; it was not docked back: {e}"), |_| String::new());
                    delegated.answer(key, json!({"ok": false, "error": format!("{command}: stopped{undone}")}));
                    continue;
                }
                // A move back has nothing to undo: it is answered once it is done.
                "app.dock.dock" => {}
                _ => match inside.cancel_within(open.req, craft_dock::session::CANCEL_GRACE) {
                    // The frame after the grace settles it, should nothing else wake the window.
                    Ok(()) => ctx.request_repaint_after(craft_dock::session::CANCEL_GRACE),
                    Err(e) => log::warn!("dock: {label}'s {} was not cancelled: {e}", open.command),
                },
            }
            at += 1;
        }
    }
}

/// The commands SolidCraft lets the app inside run (feature `commands`,
/// [`solidcraft_engine::CommandSpec::docked_app_may_run`]). Their fixed parts are made once;
/// whether each can run now follows the session.
fn offered() -> &'static [(&'static solidcraft_engine::CommandSpec, craft_dock::commands::CommandSpec)] {
    static OFFERED: std::sync::OnceLock<Vec<(&'static solidcraft_engine::CommandSpec, craft_dock::commands::CommandSpec)>> =
        std::sync::OnceLock::new();
    OFFERED.get_or_init(|| {
        use craft_dock::commands::{CommandSpec, Effect, Enabled};
        solidcraft_engine::command_specs()
            .into_iter()
            .filter_map(|spec| {
                let reads = spec.effect == craft_plugin::Effect::Read;
                spec.docked_app_may_run().then(|| {
                    let offered = CommandSpec {
                        name: spec.id.to_owned(),
                        title: spec.label.to_owned(),
                        description: spec.params.to_owned(),
                        params: spec.contract.map_or_else(|| json!({"type": "object"}), |contract| json!(contract.input_schema())),
                        result: spec.output.map_or_else(|| json!({}), |output| json!(output())),
                        effect: if reads { Effect::Read } else { Effect::Work },
                        long: false,
                        enabled: Enabled::YES,
                    };
                    (spec, offered)
                })
            })
            .collect()
    })
}

/// Whether `spec` can run in `session` now.
fn enabled_now(spec: &solidcraft_engine::CommandSpec, session: &solidcraft_engine::Session) -> craft_dock::commands::Enabled {
    match spec.allowed(session) {
        Ok(()) => craft_dock::commands::Enabled::YES,
        Err(reason) => craft_dock::commands::Enabled::no(reason),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A control request for the app inside meets the checks every control request meets
    /// first: its caller's folders and its param check. Then, with no app open, it is answered
    /// at once.
    #[test]
    fn a_docked_run_is_checked_as_any_control_request() {
        let mut h = crate::scenario::Harness::new();
        let run = json!({"command": "app.dock.run", "params": {"command": "solve.run"}});
        let alone = h.call("engine.execute", run.clone());
        assert!(alone["error"].as_str().is_some_and(|e| e.contains("app.dock.open first")), "{alone}");
        let mut checked = run.clone();
        checked["param_check"] = json!("sometimes");
        let refused = h.call("engine.execute", checked);
        assert!(refused["error"].as_str().is_some_and(|e| e.contains("`param_check` must be")), "{refused}");
        h.app.session.path = Some("/elsewhere/plate.sc".into());
        let mut scoped = run;
        scoped["allow_paths"] = json!([std::env::temp_dir().to_string_lossy()]);
        let refused = h.call("engine.execute", scoped);
        assert_eq!(refused["error"], json!(crate::control::OUTSIDE_ACTIVE_DESIGN_ERR), "{refused}");
    }

    /// A batch holding a run in the app inside is refused before any step runs, and the
    /// window's own run of one is refused with the same reason.
    #[test]
    fn a_docked_run_goes_alone() {
        let mut h = crate::scenario::Harness::new();
        let steps = json!({"commands": [
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
            {"command": "app.dock.run", "params": {"command": "solve.run"}},
        ]});
        let refused = h.call("engine.batch", steps);
        let error = refused["error"].as_str().unwrap_or_default().to_owned();
        assert!(error.starts_with("engine.batch unavailable: step 1:") && error.contains("send it on its own"), "{refused}");
        assert!(h.app.session.world_state().is_ok_and(|world| world.bodies.is_empty()), "no step ran");
        let alone = h.app.run("app.dock.run", json!({"command": "solve.run"})).expect_err("refused");
        assert!(alone.contains("send it on its own"), "{alone}");
    }

    /// The app inside is offered SolidCraft's reading commands and those that change only what
    /// the user sees, never one that switches the design, changes a setting or is saved with it.
    /// While the docked app has the keyboard, a key SolidCraft keeps stays SolidCraft's and every
    /// other key, with the typing, goes to the app; pointer events stay where they are.
    #[test]
    fn each_key_goes_to_its_owner() {
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let save = key(egui::Key::S, egui::Modifiers::COMMAND);
        let undo = key(egui::Key::Z, egui::Modifiers::COMMAND);
        let pointer = egui::Event::PointerMoved(egui::pos2(1.0, 2.0));
        let mut events = vec![pointer.clone(), save.clone(), undo.clone(), egui::Event::Text("z".into())];
        let guest = super::take_guest_keys(&mut events, |k, m| k == egui::Key::S && m == egui::Modifiers::COMMAND);
        assert_eq!(events, vec![pointer, save]);
        assert_eq!(guest, vec![undo, egui::Event::Text("z".into())]);
    }

    #[test]
    fn the_docked_app_is_offered_no_command_that_switches_the_design_or_a_setting() {
        let offered: Vec<&str> = super::offered().iter().map(|(spec, _)| spec.id).collect();
        for kept in ["view.front", "view.fit", "select.all", "select.clear"] {
            assert!(offered.contains(&kept), "{kept} is offered");
        }
        for left in ["view.next_tab", "view.previous_tab", "view.layout", "view.toolbar_reset_all", "document.close", "view.frame"] {
            assert!(!offered.contains(&left), "{left} is not offered");
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod look_tests {
    use serde_json::json;

    use crate::theme_files::{LookTables, from_value, look_of_tables};

    /// A theme that sets radii, border roles and icon colours besides its colours, on the base the
    /// interface is in (SolidCraft applies a theme with its base's darkness).
    fn workshop(radius_md: u8) -> serde_json::Value {
        let base = if solidcraft_theme::is_dark() { "dark" } else { "light" };
        json!({"format": crate::theme_files::FORMAT, "name": "Workshop", "base": base,
            "colors": {"panel": "#f4efe6", "accent": "#c0562f"},
            "radii": {"radius_md": radius_md, "control_radius": 2},
            "borders": {"control": {"width": 1, "color": "#6a5f50"},
                "bevel": {"width": 1, "highlight": "#ffffff", "light": "#eeeeee", "shadow": "#888888", "dark_shadow": "#444444"}},
            "icon_palette": {"solid": ["#c0562f", "#a8461f", "#e08a63"]}})
    }

    /// The look an app docked in SolidCraft takes is everything the theme in use sets: read back,
    /// it is SolidCraft's palette and icon colours.
    #[test]
    fn the_docked_look_is_everything_the_theme_in_use_sets() {
        let file = from_value(&workshop(3)).expect("the theme reads");
        let _theme = crate::theme::scoped_file(&file);
        let now = super::look_now();
        let look = super::look_of(now);
        assert_eq!((look.radii.get("radius_md"), look.radii.get("control_radius")), (Some(&json!(3)), Some(&json!(2))));
        assert!(look.borders.contains_key("control") && look.borders.contains_key("bevel"), "{:?}", look.borders);
        assert!(look.icon_palette.contains_key("solid"), "{:?}", look.icon_palette);
        let tables = LookTables { colors: look.colors, radii: look.radii, borders: look.borders, icon_palette: look.icon_palette };
        assert_eq!(look_of_tables(look.dark, &tables), Ok((now.0, now.2)));
    }

    /// A theme change that moves only a radius is a new look, which the host sends again.
    #[test]
    fn a_theme_that_changes_only_a_radius_is_a_new_look() {
        let before = {
            let file = from_value(&workshop(3)).expect("the theme reads");
            let _theme = crate::theme::scoped_file(&file);
            super::look_now()
        };
        let file = from_value(&workshop(6)).expect("the theme reads");
        let _theme = crate::theme::scoped_file(&file);
        assert_ne!(super::look_now(), before);
        assert_ne!(super::look_of(super::look_now()), super::look_of(before));
    }
}
