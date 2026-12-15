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
//! checks and echoes them (`cmd/dock.rs`). FieldCraft draws into textures it shares with this
//! window's GPU device, and gets the pointer and keys over the area it fills.
//!
//! In the browser FieldCraft is its own page in an `iframe` over the viewport (`WebDock`, which
//! the web app gives), with its own ribbon and no 3D layer (docs/docking-protocol.md, "On the
//! web"); `app.dock.run` and `app.dock.commands` reach it over its session, and `app.dock.undock`
//! moves its session into a browser window of its own (and `app.dock.dock` back), which the
//! browser opens only from the user's click.

use serde_json::Value;

use crate::SolveApp;

/// The app's own name, not translated: in its messages and under the workspace's row.
pub const LABEL: &str = "FieldCraft";
/// The workspace's id (`ui.workspace`): one Simulation workspace, whatever FieldCraft's own
/// workspaces are. SolidCraft enables every one of them and FieldCraft shows their tabs in one
/// row; on its own FieldCraft keeps them apart.
pub const WORKSPACE: &str = "simulation";
/// Its icon in the switcher and the menu.
pub const ICON: &str = "display";

/// Who SolidCraft is to an app docked in it, or to the app it is docked in.
#[cfg(not(target_arch = "wasm32"))]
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
    #[cfg(not(target_arch = "wasm32"))]
    desktop: desktop::State,
    #[cfg(target_arch = "wasm32")]
    web: web::State,
}

/// The browser's docking, which the web app gives ([`crate::Services::web_dock`]): the other app's
/// own page in an `iframe` of this page, offered the docking's port when it asks
/// (docs/docking-protocol.md, "Transport › Web", "Web: the iframe").
pub trait WebDock {
    /// Load the other app's page, hidden, ready to hand it the port. Nothing while it is loaded.
    fn open(&self) -> Result<(), String>;
    /// Where the other app's page is.
    fn state(&self) -> WebDockState;
    /// Act on what the other app's session said since the last call (it ended, it closed). Called
    /// every frame, shown or not; the session wakes the window when it says something.
    fn update(&self);
    /// Place it over a rectangle of this page, in CSS pixels (`[x, y, width, height]`); `scale` is
    /// the device pixels in a CSS pixel and `dark` the host's theme, for the session's welcome.
    fn place(&self, rect: [f32; 4], scale: f32, dark: bool);
    /// This page's own overlays over the page (menus, dialogs, tooltips), in CSS pixels: the page
    /// is clipped around them so they show; under a modal dialog it takes no pointer.
    fn cover(&self, overlays: &[[f32; 4]], modal: bool);
    /// Show or hide it; hidden, its page runs on.
    fn show(&self, shown: bool);
    /// Ask the other app to end (it keeps its work), then remove its page.
    fn close(&self);
    /// Run one of the other app's commands (feature `commands`), waiting at most `timeout`; returns
    /// the request, whose answer [`WebDock::take_heard`] brings.
    fn run(&self, run: craft_dock::commands::Run, timeout: std::time::Duration) -> Result<u64, String>;
    /// Ask for the other app's catalogue, waiting at most `timeout`.
    fn list_commands(&self, timeout: std::time::Duration) -> Result<u64, String>;
    /// Ask the other app to stop request `req`; past `grace` it is settled as cancelled.
    fn cancel_within(&self, req: u64, grace: std::time::Duration) -> Result<(), String>;
    /// What the other app answered, and how far its work is, since the last call.
    fn take_heard(&self) -> Vec<WebHeard>;
    /// SolidCraft's look and keys for the other app (features `look`, `keys`). Cheap to call every
    /// frame: each goes to it once its session runs and again only when it changed.
    fn share(&self, look: &craft_dock::protocol::Look, bindings: &craft_dock::protocol::Bindings);
    /// The user saved: ask the other app to save its work too (feature `document`); returns the
    /// request, whose answer [`WebDock::take_heard`] brings.
    fn save(&self) -> Result<u64, String>;
    /// Whether the other app can move into a window of its own and back (feature `undock`), and no
    /// move is under way.
    fn movable(&self) -> bool;
    /// Whether the other app is in a window of its own, or moving there: the panel is free.
    fn undocked(&self) -> bool;
    /// Move the other app into a browser window of its own; returns the request, whose answer
    /// [`WebDock::take_heard`] brings ([`WebHeard::Moved`]). The browser opens a window only
    /// within a click's activation: call it from the user's.
    fn undock(&self) -> Result<u64, String>;
    /// Move the other app back into this page; answered as [`WebDock::undock`] is.
    fn dock(&self) -> Result<u64, String>;
}

/// What the other app said about a request of [`WebDock`].
#[derive(Debug)]
pub enum WebHeard {
    /// The reply of run `req`.
    Ran { req: u64, result: Result<Value, craft_dock::envelope::Failure> },
    /// The answer to catalogue request `req`.
    Catalogue { req: u64, result: Result<craft_dock::commands::Catalogue, craft_dock::envelope::Failure> },
    /// How far its work on a request is.
    Progress(craft_dock::envelope::Progress),
    /// A key of this action, whose command SolidCraft owns, was pressed in it (`keys.pressed`).
    KeyPressed(String),
    /// How its save for request `req` went (feature `document`).
    Saved { req: u64, outcome: Result<craft_dock::protocol::SaveOutcome, craft_dock::envelope::Failure> },
    /// Whether it has work its file does not hold (`document.modified`).
    Modified(bool),
    /// The answer to move `req` ([`WebDock::undock`], [`WebDock::dock`]): `Ok` once the other app
    /// is in its new place.
    Moved { req: u64, result: Result<(), craft_dock::envelope::Failure> },
    /// The user asked, from inside the other app, for it to be `docked`, or to have a window of
    /// its own; this page decides.
    MoveWanted { docked: bool },
}

/// Where the other app's page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebDockState {
    /// No page, or it is being closed.
    Closed,
    /// Loaded, docked or about to be.
    Open,
    /// It left (its session ended and docking it again failed), and why.
    Left(String),
}

/// Whether the FieldCraft workspace is the one shown. Never while FieldCraft is in a window of its
/// own: SolidCraft then shows the workspace it was in before (docs/docking-protocol.md, Undocking).
pub fn active(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.dock_workspace.desktop.in_view()
    }
    #[cfg(target_arch = "wasm32")]
    web::active(app)
}

/// The workspace's options while it is shown: open FieldCraft in a window of its own (feature
/// `undock`).
pub(crate) fn options_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::options_items(app)
    }
    #[cfg(target_arch = "wasm32")]
    web::options_items(app)
}

/// SolidCraft's shortcuts for this frame's keys (`shortcuts`, the toolbar's), each key to its owner:
/// while the app inside has the keyboard, only on the keys SolidCraft keeps (its window's and those of
/// the commands it owns, [`crate::keymap::kept_while_docked`]); the rest stay for the app inside,
/// whose panel forwards them later in the frame.
pub(crate) fn shortcuts(app: &mut SolveApp, ctx: &egui::Context, shortcuts: impl FnOnce(&mut SolveApp, &egui::Context)) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::shortcuts(app, ctx, shortcuts);
    #[cfg(target_arch = "wasm32")]
    shortcuts(app, ctx);
}

/// The Workspace menu's rows for FieldCraft in a window of its own: dock it back, or close it.
/// Its Simulation row docks it back too ([`enter`]).
pub(crate) fn workspace_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::workspace_items(app)
    }
    #[cfg(target_arch = "wasm32")]
    web::workspace_items(app)
}

/// Show the Simulation workspace, starting FieldCraft when it is not running, or docking it back
/// when it is in a window of its own.
pub(crate) fn enter(app: &mut SolveApp) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::enter(app)
    }
    #[cfg(target_arch = "wasm32")]
    web::enter(app)
}

/// The Workspace menu's Simulation row (`id` and label), when FieldCraft is on this computer.
pub(crate) fn menu_rows(app: &SolveApp) -> Vec<(String, String)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::menu_rows(app)
    }
    #[cfg(target_arch = "wasm32")]
    web::menu_rows(app)
}

/// The workspace id shown now ([`WORKSPACE`]), while the Simulation workspace is.
pub(crate) fn current_id(app: &SolveApp) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::current_id(app)
    }
    #[cfg(target_arch = "wasm32")]
    web::active(app).then(|| WORKSPACE.to_owned())
}

/// The workspace's name in the switcher and the menu.
pub(crate) fn switcher_name() -> String {
    tr!("ui.workspace_simulation").to_string()
}

/// Leave the FieldCraft workspace for another; FieldCraft keeps running out of sight.
pub(crate) fn hide(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.dock_workspace.desktop.shown = false;
    }
    #[cfg(target_arch = "wasm32")]
    web::hide(app);
}

/// Whether the app running inside has work neither saved nor being saved, for the design `uid`
/// (the one it was given, else the one in front): its close and quit prompts ask about it with the
/// design's own changes, and Save saves both.
pub(crate) fn unsaved(app: &SolveApp, uid: u64) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::unsaved(app, uid)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // A page shows the one design the window has.
        let _ = uid;
        app.dock_workspace.web.work.unsaved()
    }
}

/// Whether a save of the app running inside is still under way: quitting waits for it.
pub(crate) fn saving(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::saving(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        app.dock_workspace.web.work.saving()
    }
}

/// The user saved: the app running inside saves its own work too.
pub(crate) fn save_too(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::save_too(app);
    #[cfg(target_arch = "wasm32")]
    web::save_too(app);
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

/// The window's GPU device, which the other app's textures are opened on.
pub(crate) fn adopt(app: &mut SolveApp, render_state: &egui_wgpu::RenderState) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.dock_workspace.desktop.render_state = Some(render_state.clone());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, render_state);
}

/// Carry out a checked `app.dock.*` command (`v`: the engine's echo of its parameters) and
/// return the reply with what was done filled in.
pub(crate) fn command(app: &mut SolveApp, command: &str, v: Value) -> Result<Value, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::command(app, command, v)
    }
    #[cfg(target_arch = "wasm32")]
    web::command(app, command, v)
}

/// Delegate control request `req` (`app.dock.run`, `app.dock.commands`, a move `app.dock.undock` or
/// `app.dock.dock`, with `params`) to the app inside ([`solidcraft_control::Delegations`]), its
/// files kept to `roots` and its params checked at `level`. Answered when the app answers (a move:
/// once it has drawn in its new place).
pub(crate) fn start_control(
    app: &mut SolveApp,
    id: &'static str,
    params: Value,
    roots: Option<Vec<String>>,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    req: &crate::control::ControlRequest,
) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::start_control(app, id, params, roots, level, req)
    }
    #[cfg(target_arch = "wasm32")]
    web::start_control(app, id, params, roots, level, req)
}

/// Every frame, shown or not: keep the window's context (the other app's messages wake it from
/// their own thread), and take in what a hidden app sent (it may have stopped).
pub(crate) fn frame(app: &mut SolveApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::frame(app, ctx);
    #[cfg(target_arch = "wasm32")]
    {
        web::frame(app, ctx);
    }
}

/// The workspace's ribbon, beside the switcher: FieldCraft's own, which SolidCraft places there.
pub(crate) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::ribbon(app, ui, rect);
    #[cfg(target_arch = "wasm32")]
    web::ribbon(app, ui, rect);
}

/// Lay the app's 3D layer over SolidCraft's own view (its results on the design), after the view
/// is drawn. Call every frame the 3D view is shown and [`active`] is not.
pub fn layer(app: &mut SolveApp, ui: &egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::layer(app, ui);
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ui);
}

/// Fill the viewport with the other app, below the ribbon. Call every frame while [`active`].
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::show(app, ui);
    #[cfg(target_arch = "wasm32")]
    web::show(app, ui);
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

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    mod agents;

    use std::path::PathBuf;
    use std::process::Command;

    use craft_dock::host::{Host, HostConfig, HostEvent};
    use craft_dock::locate::Known;
    use craft_dock::protocol::{Grid, GridPlane, Role, UpAxis, ViewState, VisualStyle};
    use craft_dock::ui::GuestPanel;
    use serde_json::{Value, json};
    use solidcraft_engine::schema::dock::DockApp;

    use crate::SolveApp;

    #[derive(Default)]
    pub(super) struct State {
        pub(super) render_state: Option<egui_wgpu::RenderState>,
        pub(super) ctx: Option<egui::Context>,
        pub(super) hosted: Option<Hosted>,
        /// Whether the workspace is the one shown (the app runs on, hidden, when it is not).
        pub(super) shown: bool,
        /// What the app said while the view was drawn, for the next frame's status line.
        said: Vec<(String, bool)>,
    }

    impl State {
        /// Whether the workspace shows the app: chosen, and the app in this window, not in one of
        /// its own.
        pub(super) fn in_view(&self) -> bool {
            self.shown && self.hosted.as_ref().is_some_and(|hosted| !hosted.host.is_undocked())
        }
    }

    /// The app's process, as the delegated control requests reach it, and where its panel was last
    /// shown, where its own window opens.
    struct Desktop<'a> {
        host: &'a mut Host,
        panel_at: Option<egui::Rect>,
    }

    impl super::delegate::Inside for Desktop<'_> {
        fn run(&mut self, run: craft_dock::commands::Run, timeout: std::time::Duration) -> Result<u64, String> {
            self.host.run(run, Some(timeout)).map_err(|e| e.to_string())
        }

        fn list_commands(&mut self, timeout: std::time::Duration) -> Result<u64, String> {
            self.host.list_commands(Some(timeout)).map_err(|e| e.to_string())
        }

        fn cancel_within(&mut self, req: u64, grace: std::time::Duration) -> Result<(), String> {
            self.host.cancel_within(req, grace).map(|_| ()).map_err(|e| e.to_string())
        }

        fn place(&mut self, docked: bool) -> Result<u64, String> {
            let moved = if docked {
                self.host.dock()
            } else {
                self.host.undock(self.panel_at.map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()]))
            };
            moved.map_err(|e| e.to_string())
        }
    }

    pub(super) struct Hosted {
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
        /// The design last named to the app: its session, revision, file and whether it had unsaved
        /// changes then.
        design: Option<(u64, u64, Option<String>, bool)>,
        /// The view the user made in the app's viewport, not yet taken as SolidCraft's own.
        view: Option<ViewState>,
        /// The look last given to the app, as it was made (feature `look`).
        look: Option<super::LookNow>,
        /// The actions the app asked for with a key pressed in it (feature `keys`), run next frame.
        pressed: Vec<String>,
        /// What the user last copied in the app, for this window's clipboard.
        copied: Option<String>,
        /// The app's runs of SolidCraft's commands, waiting for this frame (feature `commands`).
        guest_runs: Vec<(u64, String, Value)>,
        /// The control channel's requests for the app, waiting for its answers.
        asking: Vec<super::delegate::Asking>,
        /// Whether each command offered to the app can run, as last told to it.
        offered_enabled: Option<Vec<craft_dock::commands::Enabled>>,
        /// A design changed while the app's workspace is hidden, and since when it has held still:
        /// it goes to the app once the user pauses ([`DESIGN_SETTLE`]).
        design_pending: Option<(DesignKey, std::time::Instant)>,
        /// Where the app's panel was last shown, in screen points: its own window opens there.
        panel_at: Option<egui::Rect>,
        /// Whether the app was in a window of its own last frame: back from it, its workspace shows.
        was_undocked: bool,
        /// The app's MCP tools, for SolidCraft's agents (feature `mcp`).
        agents: agents::Agents,
    }

    impl Hosted {
        /// Move the app into a window of its own, where its panel was, or back into this window
        /// (feature `undock`). Returns the request, whose answer comes as an event.
        fn place(&mut self, docked: bool) -> Result<u64, String> {
            super::delegate::Inside::place(&mut Desktop { host: &mut self.host, panel_at: self.panel_at }, docked)
        }
    }

    /// A design as given to the app: its session, revision, file and whether it had unsaved changes.
    type DesignKey = (u64, u64, Option<String>, bool);

    /// How long a design changed in another workspace holds still before it goes to the app, so
    /// the app keeps up while the user works without a copy written for every step of an edit.
    const DESIGN_SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

    fn known(which: DockApp) -> Known {
        match which {
            DockApp::Fieldcraft => craft_dock::locate::FIELDCRAFT,
        }
    }

    /// Whether the Workspace menu offers FieldCraft: it is on this computer and the window draws
    /// with the GPU, whose device its textures are opened on.
    fn available(app: &SolveApp) -> bool {
        let state = &app.dock_workspace.desktop;
        state.hosted.is_some() || (state.render_state.is_some() && craft_dock::locate::locate(&known(DockApp::Fieldcraft)).is_some())
    }

    /// Take out of `events` the keys and typing that go to the app inside: every key SolidCraft does
    /// not keep (`keeps`), with the text, copy, cut and paste events.
    pub(super) fn take_guest_keys(events: &mut Vec<egui::Event>, keeps: impl Fn(egui::Key, egui::Modifiers) -> bool) -> Vec<egui::Event> {
        let (guest, host): (Vec<_>, Vec<_>) = std::mem::take(events).into_iter().partition(|event| match event {
            egui::Event::Key { key, modifiers, .. } => !keeps(*key, *modifiers),
            egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
            _ => false,
        });
        *events = host;
        guest
    }

    pub(super) fn shortcuts(app: &mut SolveApp, ctx: &egui::Context, shortcuts: impl FnOnce(&mut SolveApp, &egui::Context)) {
        let Some(hosted) = app.dock_workspace.desktop.hosted.as_ref().filter(|hosted| hosted.host.guest_has_keyboard()) else {
            shortcuts(app, ctx);
            return;
        };
        let guest = ctx.input_mut(|input| take_guest_keys(&mut input.events, |key, modifiers| hosted.host.keeps(key, modifiers)));
        shortcuts(app, ctx);
        // Back for the app inside: its panel forwards them when it is drawn.
        ctx.input_mut(|input| input.events.extend(guest));
    }

    pub(super) fn enter(app: &mut SolveApp) -> Result<(), String> {
        let state = &mut app.dock_workspace.desktop;
        if let Some(hosted) = &state.hosted {
            if hosted.host.is_undocked() {
                return app.run("app.dock.dock", json!({})).map(|_| ());
            }
            state.shown = true;
            return Ok(());
        }
        app.run("app.dock.open", json!({})).map(|_| ())
    }

    pub(super) fn menu_rows(app: &SolveApp) -> Vec<(String, String)> {
        if app.dock_workspace.desktop.hosted.is_some() || available(app) {
            vec![(super::WORKSPACE.to_owned(), super::switcher_name())]
        } else {
            Vec::new()
        }
    }

    pub(super) fn options_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
        if !super::active(app) || !undockable(app) {
            return Vec::new();
        }
        let item = crate::context_menu::cmd(app, "app.dock.undock", "Open FieldCraft in its own window");
        vec![item.with(json!({})), crate::ui_kit::Item::sep()]
    }

    pub(super) fn workspace_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
        if !app.dock_workspace.desktop.hosted.as_ref().is_some_and(|hosted| hosted.host.is_undocked()) {
            return Vec::new();
        }
        vec![
            crate::context_menu::cmd(app, "app.dock.dock", "Dock FieldCraft").with(json!({})),
            crate::context_menu::cmd(app, "app.dock.close", "Close FieldCraft").with(json!({})),
        ]
    }

    /// Whether the app open inside can move into a window of its own (feature `undock`).
    fn undockable(app: &SolveApp) -> bool {
        app.dock_workspace.desktop.hosted.as_ref().is_some_and(|hosted| hosted.host.is_connected() && hosted.host.speaks(craft_dock::undock::UNDOCK))
    }

    pub(super) fn current_id(app: &SolveApp) -> Option<String> {
        app.dock_workspace.desktop.in_view().then(|| super::WORKSPACE.to_owned())
    }

    pub(super) fn command(app: &mut SolveApp, command: &str, mut v: Value) -> Result<Value, String> {
        match command {
            "app.dock.open" => {
                let which: DockApp = serde_json::from_value(v.get("app").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                let tool_sets: Vec<String> = serde_json::from_value(v.get("tool_sets").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                let program = open(app, which, tool_sets)?;
                if let Some(reply) = v.as_object_mut() {
                    reply.insert("running".into(), json!(true));
                    reply.insert("program".into(), json!(program.display().to_string()));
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
                let Some(hosted) = &mut app.dock_workspace.desktop.hosted else {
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
    fn open(app: &mut SolveApp, which: DockApp, tool_sets: Vec<String>) -> Result<PathBuf, String> {
        let known = known(which);
        let state = &mut app.dock_workspace.desktop;
        let render_state = state
            .render_state
            .clone()
            .ok_or_else(|| format!("app.dock.open: {} needs the GPU renderer, which this window is not using", known.label))?;
        let ctx = state.ctx.clone().ok_or_else(|| "app.dock.open: the window is not up yet".to_owned())?;
        let program = craft_dock::locate::locate(&known).ok_or_else(|| {
            format!("app.dock.open: {} is not installed (set {} to its program to use a build of your own)", known.label, known.env)
        })?;
        close(app);
        let config = HostConfig {
            app: super::app_info(),
            // A first guess; the panel tells the app its real size on the first frame it shows.
            width: 800,
            height: 600,
            pixels_per_point: ctx.pixels_per_point(),
            dark_mode: ctx.global_style().visuals.dark_mode,
            tool_sets: tool_sets.clone(),
        };
        let wake = move || ctx.request_repaint();
        let host = Host::spawn(Command::new(&program), &render_state.device, &render_state.queue, &render_state.adapter, config, wake)
            .map_err(|e| format!("app.dock.open: could not start {} ({}): {e}", known.label, program.display()))?;
        log::info!("dock: started {} from {}", known.label, program.display());
        let state = &mut app.dock_workspace.desktop;
        state.hosted = Some(Hosted {
            which,
            known,
            tool_sets,
            host,
            panel: GuestPanel::default(),
            ribbon: GuestPanel::part(Role::Ribbon),
            layer: GuestPanel::part(Role::Layer3d),
            stopped: None,
            design: None,
            view: None,
            look: None,
            pressed: Vec::new(),
            copied: None,
            guest_runs: Vec::new(),
            asking: Vec::new(),
            offered_enabled: None,
            design_pending: None,
            panel_at: None,
            was_undocked: false,
            agents: agents::Agents::default(),
        });
        state.shown = true;
        Ok(program)
    }

    /// Close the app open inside this window, if any, and show Design again. Dropping the host asks
    /// the app to close (it keeps its unsaved changes for recovery) and makes sure it has.
    fn close(app: &mut SolveApp) {
        let state = &mut app.dock_workspace.desktop;
        state.shown = false;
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

    pub(super) fn start_control(
        app: &mut SolveApp,
        id: &'static str,
        params: Value,
        roots: Option<Vec<String>>,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        req: &crate::control::ControlRequest,
    ) -> Result<(), String> {
        let Some(mut hosted) = app.dock_workspace.desktop.hosted.take() else {
            return Err(format!("{id}: no app is open inside SolidCraft (app.dock.open first)"));
        };
        let label = hosted.known.label;
        let wake = app.dock_workspace.desktop.ctx.clone();
        let mut inside = Desktop { host: &mut hosted.host, panel_at: hosted.panel_at };
        let started = super::delegate::start(app, &mut inside, label, id, params, roots, level, req, wake);
        let result = started.map(|asking| hosted.asking.push(asking));
        app.dock_workspace.desktop.hosted = Some(hosted);
        result
    }

    /// Answer each control request still waiting for the app: it will not answer, as it `why`.
    fn unanswered(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted, why: &str) {
        super::delegate::unanswered(delegated, &mut hosted.asking, hosted.known.label, why);
    }

    /// Answer the control request waiting for request `req`'s answer, if one is.
    fn answer_asking(
        delegated: &mut solidcraft_control::Delegations,
        hosted: &mut Hosted,
        req: u64,
        answer: Result<(&str, Value), craft_dock::envelope::Failure>,
    ) -> bool {
        super::delegate::answer(delegated, &mut hosted.asking, hosted.known.label, req, answer)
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

    /// Offer the app inside SolidCraft's commands, each enabled as it is now: the host tells it
    /// when that changes.
    fn offer_commands(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        if !hosted.host.is_connected() || !hosted.host.speaks(craft_dock::commands::COMMANDS) {
            return;
        }
        let enabled: Vec<craft_dock::commands::Enabled> = offered().iter().map(|(spec, _)| enabled_now(spec, &app.session)).collect();
        if hosted.offered_enabled.as_ref() == Some(&enabled) {
            return;
        }
        let catalogue = offered()
            .iter()
            .zip(&enabled)
            .map(|((_, offered), enabled)| craft_dock::commands::CommandSpec { enabled: enabled.clone(), ..offered.clone() })
            .collect();
        hosted.host.set_catalogue(catalogue);
        hosted.offered_enabled = Some(enabled);
    }

    /// Run the commands of SolidCraft's the app inside asked for, as SolidCraft's own buttons run
    /// them, and answer each.
    fn run_for_guest(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        let runs = std::mem::take(&mut hosted.guest_runs);
        for (req, name, params) in runs {
            // The host's side handed on only offered commands; whether one can run is as the
            // session is now, after the runs before it.
            let result = offered()
                .iter()
                .find(|(spec, _)| spec.id == name)
                .ok_or_else(|| craft_dock::commands::unknown(&name))
                .and_then(|(spec, _)| craft_dock::commands::admit(&name, &enabled_now(spec, &app.session)))
                .and_then(|()| app.run(&name, params).map_err(craft_dock::commands::failed));
            let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
            if let Err(e) = hosted.host.answer_run(req, result) {
                log::warn!("dock: the answer to {}'s run of {name} was not sent: {e}", hosted.known.label);
            }
        }
    }

    /// Whether `spec` can run in `session` now.
    fn enabled_now(spec: &solidcraft_engine::CommandSpec, session: &solidcraft_engine::Session) -> craft_dock::commands::Enabled {
        match spec.allowed(session) {
            Ok(()) => craft_dock::commands::Enabled::YES,
            Err(reason) => craft_dock::commands::Enabled::no(reason),
        }
    }

    /// How long a frame waits for the app's layer drawn from a moved camera (lock-step) before it
    /// shows the newest layer it has.
    const LOCKSTEP_WAIT: std::time::Duration = std::time::Duration::from_millis(30);

    /// Keep what the app said for the next frame's status line (said while drawing the view).
    fn tell_later(state: &mut State, said: Said) {
        state.said.extend(said);
    }

    pub(super) fn frame(app: &mut SolveApp, ctx: &egui::Context) {
        let state = &mut app.dock_workspace.desktop;
        if state.ctx.is_none() {
            state.ctx = Some(ctx.clone());
        }
        // Docked back from a window of its own: its workspace shows again, with it inside.
        if let Some(hosted) = &mut state.hosted {
            let undocked = hosted.host.is_undocked();
            if std::mem::replace(&mut hosted.was_undocked, undocked) && !undocked {
                state.shown = true;
            }
        }
        // The app draws its panel only while its workspace shows it; over Design it draws only the
        // layer.
        let shown = state.in_view();
        if let Some(hosted) = &mut state.hosted {
            // What the user copied in the app is on this window's clipboard, as its own copies are.
            if let Some(text) = hosted.copied.take() {
                ctx.copy_text(text);
            }
            // Undocked, it shows in its own window: the host says nothing about its surfaces.
            if !hosted.host.is_undocked() {
                hosted.host.set_shown(shown);
            }
            // With its panel hidden the app still runs its passes when it asks, drawing nothing,
            // so it keeps up with the design and the view; on show its first frame is current.
            if !shown && ctx.input(|input| input.viewport().visible()) != Some(false) {
                hosted.host.begin_frame();
            }
        }
        let said = std::mem::take(&mut state.said);
        share_view(app);
        offer_commands(app);
        run_for_guest(app);
        if let Some(hosted) = &mut app.dock_workspace.desktop.hosted {
            let mut inside = Desktop { host: &mut hosted.host, panel_at: hosted.panel_at };
            super::delegate::cancel_stopped(&mut app.delegated, &mut hosted.asking, &mut inside, hosted.known.label, ctx);
        }
        share_look_and_keys(app);
        press_for_guest(app);
        if !shown {
            share_design(app, false);
        }
        tell(app, said);
        let state = &mut app.dock_workspace.desktop;
        if !state.in_view()
            && let Some(hosted) = &mut state.hosted
        {
            let said = take_events(&mut app.delegated, hosted);
            tell(app, said);
        }
        // The app's tools for SolidCraft's agents: their calls go out, and an app that stopped
        // takes its tools with it.
        if let Some(hosted) = &mut app.dock_workspace.desktop.hosted {
            match &hosted.stopped {
                Some(reason) => hosted.agents.end(&mut app.docked_tools, &mut app.delegated, reason),
                None => hosted.agents.sync(&mut hosted.host, &mut app.docked_tools, &mut app.delegated, ctx),
            }
        }
    }

    /// One view of the design in both apps (feature `view`): the view the user made in the app's
    /// viewport becomes SolidCraft's, then SolidCraft's goes to the app, which shows it when its
    /// workspace takes over and draws its layer in its style. The host sends only a changed view,
    /// and never the one it took back.
    fn share_view(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        if let Some(view) = hosted.view.take() {
            take_view(app, view);
        }
        let view = view_of(app);
        if let Some(hosted) = &mut app.dock_workspace.desktop.hosted {
            hosted.host.set_view(view);
        }
    }

    /// SolidCraft's look for the app inside to take as its own (feature `look`), built again only
    /// when what it is made from changed; and its keys for the actions both apps have (feature
    /// `keys`), which the host sends only when they changed.
    fn share_look_and_keys(app: &mut SolveApp) {
        // Once the app has said hello: before, it is not known whether it takes them.
        if !app.dock_workspace.desktop.hosted.as_ref().is_some_and(|hosted| hosted.host.is_connected()) {
            return;
        }
        let bindings = super::bindings_of(app);
        let kept = crate::keymap::kept_while_docked(app);
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        hosted.host.set_keys(&bindings);
        hosted.host.keep_keys(kept);
        let now = super::look_now();
        if hosted.look != Some(now) {
            hosted.host.set_look(&super::look_of(now));
            hosted.look = Some(now);
        }
    }

    /// The actions the app asked for with a key pressed in it (`keys.pressed`), each run as if its key
    /// were pressed in this window: the key goes into a later frame's input, where SolidCraft keeps
    /// it. Only the actions whose commands SolidCraft owns.
    fn press_for_guest(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        for action in std::mem::take(&mut hosted.pressed) {
            super::press_as_own(app, &action);
        }
    }

    /// SolidCraft's view as the protocol carries it: the camera as drawn (the projection the view
    /// is drawn with, not the camera's stored angle), the visual style and the grid, in millimetres.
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

    pub(super) fn saving(app: &SolveApp) -> bool {
        app.dock_workspace.desktop.hosted.as_ref().is_some_and(|hosted| hosted.host.work().saving())
    }

    pub(super) fn unsaved(app: &SolveApp, uid: u64) -> bool {
        let Some(hosted) = &app.dock_workspace.desktop.hosted else { return false };
        let given = hosted.design.as_ref().map_or(app.session.uid, |design| design.0);
        given == uid && hosted.host.work().unsaved()
    }

    pub(super) fn save_too(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        let label = hosted.known.label;
        if let Err(e) = hosted.host.save() {
            log::warn!("dock: {label} was not asked to save: {e}");
            let reason = e.to_string();
            let text = tr!(app, "ui.dock_save_failed", app = label, reason = &reason).to_string();
            app.set_localized_status(text, true);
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

    fn take_events(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted) -> Said {
        let mut said = Vec::new();
        let events = hosted.host.poll();
        handle_events(delegated, hosted, &mut said, events);
        said
    }

    /// Handle what the app sent ([`Host::poll`]'s events), adding what it says for the status line
    /// to `said`, and answering the control requests its answers complete.
    fn handle_events(delegated: &mut solidcraft_control::Delegations, hosted: &mut Hosted, said: &mut Said, events: Vec<HostEvent>) {
        let label = hosted.known.label;
        for event in events {
            match event {
                HostEvent::Connected { app, tool_sets } => {
                    log::info!("dock: {app} is running inside SolidCraft");
                    hosted.agents.connected(&mut hosted.host, app);
                    // Every one of its workspaces, shown as one (its tabs in one row), unless the
                    // opener chose (`app.dock.open {tool_sets}`).
                    if hosted.tool_sets.is_empty() && !tool_sets.is_empty() {
                        hosted.tool_sets = tool_sets.iter().map(|set| set.id.clone()).collect();
                        hosted.host.set_tool_sets(hosted.tool_sets.clone());
                    }
                }
                HostEvent::Exited(reason) => {
                    log::warn!("dock: {} stopped: {reason}", hosted.known.label);
                    // Its runs of SolidCraft's commands are not run for nobody.
                    hosted.guest_runs.clear();
                    unanswered(delegated, hosted, "stopped");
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
                    said.push(super::saved_said(outcome));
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
                HostEvent::UndockClosed => {
                    if let Err(e) = hosted.place(true) {
                        said.push((tr!("ui.dock_move_failed", app = label, reason = &e.to_string()).to_string(), true));
                    }
                }
                // The answer to a control request's move completes its reply; one the window made
                // itself says only a refusal.
                HostEvent::Undocked { req, result } | HostEvent::Docked { req, result } => {
                    if super::delegate::waits(&hosted.asking, req) {
                        let undocked = hosted.host.is_undocked();
                        answer_asking(delegated, hosted, req, result.map(|()| ("undocked", json!(undocked))));
                    } else if let Err(failure) = result {
                        log::warn!("dock: {label} did not move: {failure}");
                        said.push((tr!("ui.dock_move_failed", app = label, reason = &failure.to_string()).to_string(), true));
                    }
                }
                HostEvent::Catalogue { req, result } => {
                    if !answer_asking(delegated, hosted, req, result.map(|catalogue| ("commands", json!(catalogue.commands)))) {
                        log::warn!("dock: {label} sent its catalogue for request {req}, which nobody waits for");
                    }
                }
                // A control request's progress goes to it: an `app.dock.run`'s, or an agent's tool call's.
                HostEvent::Progress(progress) => {
                    if let Some(progress) = super::delegate::progress(delegated, &hosted.asking, progress) {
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
                        if let Err(e) = hosted.host.answer_run(req, Err(craft_dock::envelope::Failure::cancelled())) {
                            log::warn!("dock: {label}'s cancelled run was not answered: {e}");
                        }
                    }
                }
                HostEvent::McpTools { result, .. } => hosted.agents.listed(result),
                HostEvent::McpToolsChanged => hosted.agents.list(&mut hosted.host),
                HostEvent::McpCalled { req, result } => hosted.agents.called(delegated, req, result),
                // The app's unsaved work is not shown yet: its own panel shows it.
                HostEvent::Frame | HostEvent::ToolSetsChanged(_) | HostEvent::Modified(_) | HostEvent::CommandsChanged { .. } => {}
            }
        }
    }

    pub(super) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
        let undockable = undockable(app);
        let state = &mut app.dock_workspace.desktop;
        let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
        let label = hosted.known.label;
        let t = solidcraft_theme::Tokens::get();
        // The way into a window of its own, at the ribbon's right end (feature `undock`).
        let (rect, undock_at) = if undockable {
            let at = egui::Rect::from_center_size(
                egui::pos2(rect.right() - t.space_8 - t.control_height / 2.0, rect.center().y),
                egui::Vec2::splat(t.control_height),
            );
            (egui::Rect::from_min_max(rect.min, egui::pos2(at.left() - t.space_8, rect.max.y)), Some(at))
        } else {
            (rect, None)
        };
        let mut chosen = None;
        if let Some(at) = undock_at {
            let undock = crate::ui_kit::icon_button_at(ui, at, "window_other", tr!("cmd.app.dock.undock"));
            crate::scenario::publish_target("dock:undock", undock.rect);
            if undock.clicked() {
                chosen = Some(("app.dock.undock", json!({})));
            }
        }
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace-ribbon").max_rect(rect));
        child.set_clip_rect(child.clip_rect().intersect(rect));
        if hosted.host.offered_parts().iter().any(|part| part.role == Role::Ribbon) {
            // FieldCraft's ribbon, drawn there by FieldCraft: its tabs and buttons.
            hosted.ribbon.show(&mut child, &mut hosted.host, render_state);
        } else {
            // A FieldCraft that cannot draw its ribbon on its own keeps it in its panel; this card
            // only gives the way out.
            let mut inner = child.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(t.space_8, 0.0))));
            inner.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::ui_kit::button(ui, tr!("ui.dock_close", app = label), crate::ui_kit::Button::Small).clicked() {
                    chosen = Some(("app.dock.close", json!({})));
                }
            });
        }
        run_chosen(app, chosen);
    }

    /// Name the design open in SolidCraft to the app as its geometry, when it changed since it was
    /// last named (feature `design`): the saved file, or, with unsaved changes or none saved yet, a
    /// copy written to SolidCraft's cache folder for the app to read.
    fn share_design(app: &mut SolveApp, now: bool) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        if !hosted.host.is_connected() || !hosted.host.speaks(craft_dock::protocol::DESIGN) {
            return;
        }
        let session = &app.session;
        let key: DesignKey = (session.uid, session.revision, session.path.clone(), session.is_dirty());
        if hosted.design.as_ref() == Some(&key) {
            hosted.design_pending = None;
            return;
        }
        // Changed in another workspace: given once the user pauses, not for every step.
        if !now {
            let since = match &hosted.design_pending {
                Some((pending, since)) if *pending == key => *since,
                _ => {
                    hosted.design_pending = Some((key, std::time::Instant::now()));
                    if let Some(ctx) = &app.dock_workspace.desktop.ctx {
                        ctx.request_repaint_after(DESIGN_SETTLE);
                    }
                    return;
                }
            };
            if since.elapsed() < DESIGN_SETTLE {
                return;
            }
        }
        hosted.design_pending = None;
        let name = session
            .path
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map_or_else(|| "Untitled".to_owned(), |stem| stem.to_string_lossy().into_owned());
        let path = match &session.path {
            Some(path) if !key.3 => Ok(path.clone()),
            _ => write_design_copy(app, key.0),
        };
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        let design = craft_dock::DesignId(key.0);
        hosted.design = Some(key);
        let label = hosted.known.label;
        match path.map_err(|e| e.to_string()).and_then(|path| hosted.host.set_design(design, &path, &name, Vec::new()).map_err(|e| e.to_string())) {
            Ok(_) => {}
            Err(reason) => {
                log::warn!("dock: the design was not given to {label}: {reason}");
                let text = tr!(app, "ui.dock_design_refused", app = label, reason = &reason).to_string();
                app.set_localized_status(text, true);
            }
        }
    }

    /// Write the design as it is now to SolidCraft's cache folder, for the app inside to read, and
    /// return the file. The open design keeps its own file and its unsaved changes.
    fn write_design_copy(app: &SolveApp, uid: u64) -> Result<String, String> {
        let dir = solidcraft_engine::recovery::cache_dir().ok_or("no cache folder")?.join("dock");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("design-{uid}.solidcraft"));
        let mut copy = app.session.scratch();
        copy.execute("file.save_as", &json!({"path": path.display().to_string(), "overwrite": true})).map_err(|e| e.to_string())?;
        Ok(path.display().to_string())
    }

    pub(super) fn layer(app: &mut SolveApp, ui: &egui::Ui) {
        let Some(rect) = app.viewport.rect.filter(|rect| rect.is_positive() && rect.is_finite()) else { return };
        let aspect = f64::from(rect.width()) / f64::from(rect.height()).max(1.0);
        // The camera the view is drawn with: its angle is the perspective preference's, which the
        // stored camera's need not be.
        let cam = crate::viewport::drawn_camera(app);
        let (near, far) = cam.clip(crate::viewport::scene_radius(app));
        // Where the app may put its legend: the view less SolidCraft's floating cards and controls.
        let free = crate::viewport_layout::free_rect(rect, &crate::shell::covered_rects(app)).shrink(8.0);
        let clear = (free.is_positive() && rect.contains_rect(free))
            .then(|| [free.left() - rect.left(), free.top() - rect.top(), free.width(), free.height()]);
        let camera = craft_dock::protocol::Camera {
            // The host numbers each camera it sends (`Host::set_camera`).
            serial: 0,
            view: cam.view().to_f32(),
            projection: cam.proj(aspect, near, far).to_f32(),
            reversed_z: false,
            clear,
        };
        let shown = app.session.uid;
        let state = &mut app.dock_workspace.desktop;
        let (Some(hosted), Some(_)) = (&mut state.hosted, &state.render_state) else { return };
        if hosted.stopped.is_some() || hosted.host.is_undocked() || !hosted.host.offered_parts().iter().any(|part| part.role == Role::Layer3d) {
            return;
        }
        // The app's results belong to the design it was given: laid over another tab's design they
        // would sit on parts they were never solved on.
        if hosted.design.as_ref().is_none_or(|(uid, ..)| *uid != shown) {
            return;
        }
        let moved = hosted.host.set_camera(camera);
        hosted.layer.place_layer(ui, &mut hosted.host, rect);
        // Lock-step: when the camera moved, wait for the layer drawn from it, so the results and
        // the design are drawn from one camera and the results do not trail the orbit. A slow app
        // shows its newest layer after the wait instead.
        if let Some(serial) = moved {
            let events = hosted.host.wait_for_frame(craft_dock::protocol::Surface::Part(Role::Layer3d), serial, LOCKSTEP_WAIT);
            let mut said = Vec::new();
            handle_events(&mut app.delegated, hosted, &mut said, events);
            tell_later(&mut app.dock_workspace.desktop, said);
        }
        let state = &mut app.dock_workspace.desktop;
        let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
        hosted.layer.paint_layer(ui, &hosted.host, render_state, rect);
    }

    pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
        share_design(app, true);
        // The app takes the area Design's view takes, under the floating ribbon, so one camera
        // draws one picture in both; what it draws over its view keeps to the part SolidCraft's
        // cards and controls leave uncovered (`surface.resize`'s `clear`).
        let rect = ui.max_rect();
        app.viewport.rect = Some(rect);
        let clear = uncovered(rect, &crate::shell::covered_rects(app));
        let state = &mut app.dock_workspace.desktop;
        let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
        hosted.host.set_clear(clear);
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
                hosted.panel.show(ui, &mut hosted.host, render_state);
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

    /// The part of `rect` that `covered` leaves free, `[x, y, width, height]` from `rect`'s corner,
    /// as `surface.resize` carries it; `None` when nothing covers it (or nothing is left).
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
}

#[cfg(target_arch = "wasm32")]
mod web {
    use serde_json::{Value, json};

    use super::{WebDockState, WebHeard};
    use crate::SolveApp;

    #[derive(Default)]
    pub(super) struct State {
        /// Whether the workspace is the one shown (the page runs on, hidden, when it is not).
        shown: bool,
        asking: Vec<super::delegate::Asking>,
        /// The window's context, which a delegated request wakes.
        ctx: Option<egui::Context>,
        /// The overlays and the modal flag last given to the page, so it is clipped only on a
        /// change.
        covered: (Vec<[f32; 4]>, bool),
        /// SolidCraft's look as last made for the page (feature `look`), and what it was made from.
        look: Option<(super::LookNow, craft_dock::protocol::Look)>,
        /// The page's unsaved work, as the desktop's host keeps it (feature `document`).
        pub(super) work: craft_dock::document::GuestWork,
        /// Whether the app was in a window of its own last frame: back from it, its workspace shows.
        was_undocked: bool,
    }

    /// Every frame: what the app's session said (it ended, it closed), SolidCraft's look and keys
    /// for it, the answers and progress of the control requests delegated to the app, its moves,
    /// their cancels, and the keys of SolidCraft's actions pressed in it.
    pub(super) fn frame(app: &mut SolveApp, ctx: &egui::Context) {
        app.dock_workspace.web.ctx = Some(ctx.clone());
        let Some(dock) = app.services.web_dock.as_deref() else { return };
        dock.update();
        // Docked back from a window of its own: its workspace shows again, with it inside.
        let undocked = dock.undocked();
        if std::mem::replace(&mut app.dock_workspace.web.was_undocked, undocked) && !undocked && dock.state() == WebDockState::Open {
            app.dock_workspace.web.shown = true;
        }
        if dock.state() == WebDockState::Open {
            let now = super::look_now();
            let web = &mut app.dock_workspace.web;
            if web.look.as_ref().is_none_or(|(made_from, _)| *made_from != now) {
                web.look = Some((now, super::look_of(now)));
            }
            if let Some((_, look)) = &app.dock_workspace.web.look {
                dock.share(look, &super::bindings_of(app));
            }
        }
        let label = super::LABEL;
        let web = &mut app.dock_workspace.web;
        let mut pressed = Vec::new();
        let mut said = Vec::new();
        for heard in dock.take_heard() {
            match heard {
                WebHeard::Ran { req, result } => {
                    if !super::delegate::answer(&mut app.delegated, &mut web.asking, label, req, result.map(|value| ("result", value))) {
                        log::warn!("dock: {label} answered command request {req}, which nobody waits for");
                    }
                }
                WebHeard::Catalogue { req, result } => {
                    let answer = result.map(|catalogue| ("commands", json!(catalogue.commands)));
                    if !super::delegate::answer(&mut app.delegated, &mut web.asking, label, req, answer) {
                        log::warn!("dock: {label} sent its catalogue for request {req}, which nobody waits for");
                    }
                }
                WebHeard::Progress(progress) => {
                    if let Some(progress) = super::delegate::progress(&mut app.delegated, &web.asking, progress) {
                        log::info!("dock: {label}'s progress on request {}, which nobody waits for", progress.req);
                    }
                }
                WebHeard::KeyPressed(action) => pressed.push(action),
                WebHeard::Saved { req, outcome } => {
                    log::info!("dock: {label} answered save request {req}: {outcome:?}");
                    web.work.answered(req, &outcome);
                    said.push(super::saved_said(outcome));
                }
                WebHeard::Modified(modified) => web.work.noted(modified),
                // The answer to a control request's move completes its reply; one the window made
                // itself says only a refusal.
                WebHeard::Moved { req, result } => {
                    if super::delegate::waits(&web.asking, req) {
                        let answer = result.map(|()| ("undocked", json!(dock.undocked())));
                        super::delegate::answer(&mut app.delegated, &mut web.asking, label, req, answer);
                    } else if let Err(failure) = result {
                        said.push((tr!("ui.dock_move_failed", app = label, reason = &failure.to_string()).to_string(), true));
                    }
                }
                // The user's ask from inside the app: SolidCraft agrees.
                WebHeard::MoveWanted { docked } => {
                    if let Err(e) = if docked { dock.dock() } else { dock.undock() } {
                        said.push((tr!("ui.dock_move_failed", app = label, reason = &e).to_string(), true));
                    }
                }
            }
        }
        super::delegate::cancel_stopped(&mut app.delegated, &mut web.asking, &mut Page(dock), label, ctx);
        if dock.state() != WebDockState::Open {
            super::delegate::unanswered(&mut app.delegated, &mut web.asking, label, "is not open");
        }
        for action in pressed {
            super::press_as_own(app, &action);
        }
        for (text, error) in said {
            app.set_localized_status(text, error);
        }
    }

    /// The user's Save asks the app's page to save its work too, once its session agreed
    /// `document`.
    pub(super) fn save_too(app: &mut SolveApp) {
        let Some(dock) = app.services.web_dock.as_deref() else { return };
        if dock.state() != WebDockState::Open {
            return;
        }
        match dock.save() {
            Ok(req) => app.dock_workspace.web.work.asked(req),
            Err(e) => {
                log::warn!("dock: {} was not asked to save: {e}", super::LABEL);
                let text = tr!(app, "ui.dock_save_failed", app = super::LABEL, reason = &e).to_string();
                app.set_localized_status(text, true);
            }
        }
    }

    /// The workspace's options while it is shown: open FieldCraft in a window of its own.
    pub(super) fn options_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
        match app.services.web_dock.as_deref() {
            Some(dock) if active(app) && dock.movable() => {
                vec![
                    crate::context_menu::cmd(app, "app.dock.undock", "Open FieldCraft in its own window").with(json!({})),
                    crate::ui_kit::Item::sep(),
                ]
            }
            _ => Vec::new(),
        }
    }

    /// The app's page, as the delegated control requests reach it.
    struct Page<'a>(&'a dyn super::WebDock);

    impl super::delegate::Inside for Page<'_> {
        fn run(&mut self, run: craft_dock::commands::Run, timeout: std::time::Duration) -> Result<u64, String> {
            self.0.run(run, timeout)
        }

        fn list_commands(&mut self, timeout: std::time::Duration) -> Result<u64, String> {
            self.0.list_commands(timeout)
        }

        fn cancel_within(&mut self, req: u64, grace: std::time::Duration) -> Result<(), String> {
            self.0.cancel_within(req, grace)
        }

        fn place(&mut self, docked: bool) -> Result<u64, String> {
            if docked { self.0.dock() } else { self.0.undock() }
        }
    }

    /// Hand `app.dock.run` or `app.dock.commands` to the app inside, answered when it answers
    /// ([`super::delegate`]), as the desktop does.
    pub(super) fn start_control(
        app: &mut SolveApp,
        id: &'static str,
        params: Value,
        roots: Option<Vec<String>>,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        req: &crate::control::ControlRequest,
    ) -> Result<(), String> {
        let Some(dock) = app.services.web_dock.take() else {
            return Err(format!("{id}: this page cannot open {}", super::LABEL));
        };
        let started = if dock.state() == WebDockState::Open {
            let wake = app.dock_workspace.web.ctx.clone();
            super::delegate::start(app, &mut Page(dock.as_ref()), super::LABEL, id, params, roots, level, req, wake)
        } else {
            Err(format!("{id}: {} is not open inside SolidCraft (app.dock.open first)", super::LABEL))
        };
        app.services.web_dock = Some(dock);
        started.map(|asking| app.dock_workspace.web.asking.push(asking))
    }

    fn state(app: &SolveApp) -> WebDockState {
        app.services.web_dock.as_ref().map_or(WebDockState::Closed, |dock| dock.state())
    }

    /// Whether the workspace shows the app: chosen, open, and in this page, not in a window of its
    /// own (or moving there).
    pub(super) fn active(app: &SolveApp) -> bool {
        app.dock_workspace.web.shown && state(app) != WebDockState::Closed && !undocked(app)
    }

    fn undocked(app: &SolveApp) -> bool {
        app.services.web_dock.as_deref().is_some_and(|dock| dock.undocked())
    }

    /// Open the app inside, or dock it back from its own window.
    pub(super) fn enter(app: &mut SolveApp) -> Result<(), String> {
        let command = if undocked(app) && state(app) == WebDockState::Open { "app.dock.dock" } else { "app.dock.open" };
        app.run(command, json!({})).map(|_| ())
    }

    /// The Workspace menu's rows while the app is in a window of its own: dock it back, or close it.
    pub(super) fn workspace_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
        if !undocked(app) || state(app) != WebDockState::Open {
            return Vec::new();
        }
        vec![
            crate::context_menu::cmd(app, "app.dock.dock", "Dock FieldCraft").with(json!({})),
            crate::context_menu::cmd(app, "app.dock.close", "Close FieldCraft").with(json!({})),
        ]
    }

    /// The workspace's ribbon card: the app draws its own ribbon in its page, so the card holds
    /// the way into a window of its own, at its right end (feature `undock`).
    pub(super) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
        if !app.services.web_dock.as_deref().is_some_and(|dock| dock.movable()) {
            return;
        }
        let t = solidcraft_theme::Tokens::get();
        let at = egui::Rect::from_center_size(
            egui::pos2(rect.right() - t.space_8 - t.control_height / 2.0, rect.center().y),
            egui::Vec2::splat(t.control_height),
        );
        let undock = crate::ui_kit::icon_button_at(ui, at, "window_other", tr!("cmd.app.dock.undock"));
        crate::scenario::publish_target("dock:undock", undock.rect);
        // In the click's own frame: the browser opens a window only within its activation.
        if undock.clicked()
            && let Err(error) = app.run("app.dock.undock", json!({}))
        {
            app.set_status(error, true);
        }
    }

    pub(super) fn menu_rows(app: &SolveApp) -> Vec<(String, String)> {
        if app.services.web_dock.is_some() { vec![(super::WORKSPACE.to_owned(), super::switcher_name())] } else { Vec::new() }
    }

    pub(super) fn hide(app: &mut SolveApp) {
        app.dock_workspace.web.shown = false;
        if let Some(dock) = &app.services.web_dock {
            dock.show(false);
        }
    }

    pub(super) fn command(app: &mut SolveApp, command: &str, v: Value) -> Result<Value, String> {
        let dock = app.services.web_dock.as_ref().ok_or_else(|| format!("{command}: this page cannot open FieldCraft"))?;
        match command {
            "app.dock.open" => {
                dock.open().map_err(|e| format!("{command}: {e}"))?;
                app.dock_workspace.web.shown = true;
                Ok(v)
            }
            "app.dock.close" => {
                dock.close();
                app.dock_workspace.web.shown = false;
                Ok(v)
            }
            // The window's own move (its menu, the app's ask): its answer, or refusal, comes as
            // heard. A control request waits for it instead (`start_control`).
            "app.dock.undock" | "app.dock.dock" => {
                let moved = if command == "app.dock.dock" { dock.dock() } else { dock.undock() };
                moved.map_err(|e| format!("{command}: {}: {e}", super::LABEL))?;
                Ok(v)
            }
            other => Err(format!("{other}: not in the browser")),
        }
    }

    /// The page goes over the part of the viewport SolidCraft's cards, panels and bars leave
    /// uncovered: they are drawn in SolidCraft's canvas, under the `iframe`. SolidCraft's menus,
    /// dialogs and tooltips over the page are cut out of it, so they show.
    pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        app.viewport.rect = Some(rect);
        let free = crate::viewport_layout::free_rect(rect, &crate::shell::persistent_rects(app));
        let t = solidcraft_theme::Tokens::get();
        solidcraft_viewport_egui::paint_background(ui.painter(), rect, t.viewport_top, t.viewport_middle, t.viewport_bottom);
        if let WebDockState::Left(reason) = state(app) {
            left(app, ui, rect, &reason);
            return;
        }
        let Some(dock) = &app.services.web_dock else { return };
        if !free.is_positive() {
            // The cards cover the whole viewport: nothing of the page would show.
            dock.show(false);
            return;
        }
        // A point is `zoom_factor` CSS pixels: eframe's web runner takes the device's pixel ratio
        // as the native scale.
        let css = ui.ctx().zoom_factor();
        let device = ui.ctx().pixels_per_point() / css;
        let page = |r: egui::Rect| [r.left() * css, r.top() * css, r.width() * css, r.height() * css];
        dock.place(page(free), device, ui.visuals().dark_mode);
        let (overlays, modal) = overlays(ui.ctx(), free);
        let covered = (overlays.iter().copied().map(page).collect::<Vec<_>>(), modal);
        if covered != app.dock_workspace.web.covered {
            dock.cover(&covered.0, covered.1);
            app.dock_workspace.web.covered = covered;
        }
        dock.show(true);
    }

    /// SolidCraft's areas drawn above the view that meet `over` (popups, menus, tooltips, windows,
    /// the pop-out ribbon), from the last frame, in a stable order; and whether a modal is open.
    fn overlays(ctx: &egui::Context, over: egui::Rect) -> (Vec<egui::Rect>, bool) {
        ctx.memory(|memory| {
            let mut rects: Vec<egui::Rect> = memory
                .areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|layer| layer.order > egui::Order::Background)
                .filter_map(|layer| memory.area_rect(layer.id))
                .filter(|r| r.is_positive() && r.intersects(over))
                .collect();
            rects.sort_by(|a, b| {
                (a.min.x, a.min.y, a.max.x, a.max.y).partial_cmp(&(b.min.x, b.min.y, b.max.x, b.max.y)).unwrap_or(std::cmp::Ordering::Equal)
            });
            rects.dedup();
            (rects, memory.top_modal_layer().is_some())
        })
    }

    /// The other app left: say why and offer to open it again.
    fn left(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect, reason: &str) {
        let label = super::LABEL;
        let mut again = false;
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace-left").max_rect(rect));
        child.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.label(tr!("ui.dock_stopped", app = label, reason = reason));
            ui.add_space(8.0);
            again = crate::ui_kit::button(ui, tr!("ui.dock_restart", app = label), crate::ui_kit::Button::Primary).clicked();
        });
        if again && let Err(error) = app.run("app.dock.open", json!({})) {
            app.set_status(error, true);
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
