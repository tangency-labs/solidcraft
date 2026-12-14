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
//! Desktop only: the web has no child processes.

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

#[derive(Default)]
pub struct State {
    #[cfg(not(target_arch = "wasm32"))]
    desktop: desktop::State,
}

/// Whether the FieldCraft workspace is the one shown.
pub fn active(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let state = &app.dock_workspace.desktop;
        state.shown && state.hosted.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// Show the Simulation workspace, starting FieldCraft when it is not running.
pub(crate) fn enter(app: &mut SolveApp) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::enter(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        Err("FieldCraft opens inside SolidCraft only in the desktop app".to_owned())
    }
}

/// The Workspace menu's Simulation row (`id` and label), when FieldCraft is on this computer.
pub(crate) fn menu_rows(app: &SolveApp) -> Vec<(String, String)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::menu_rows(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        Vec::new()
    }
}

/// The workspace id shown now ([`WORKSPACE`]), while the Simulation workspace is.
pub(crate) fn current_id(app: &SolveApp) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        desktop::current_id(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        None
    }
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
    let _ = app;
}

/// The user saved: the app running inside saves its own work too.
pub(crate) fn save_too(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::save_too(app);
    #[cfg(target_arch = "wasm32")]
    let _ = app;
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
    {
        let _ = (app, v);
        Err(format!("{command}: another app opens inside SolidCraft only in the desktop app"))
    }
}

/// Every frame, shown or not: keep the window's context (the other app's messages wake it from
/// their own thread), and take in what a hidden app sent (it may have stopped).
pub(crate) fn frame(app: &mut SolveApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::frame(app, ctx);
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

/// The workspace's ribbon, beside the switcher: FieldCraft's own, which SolidCraft places there.
pub(crate) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::ribbon(app, ui, rect);
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ui, rect);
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
    let _ = (app, ui);
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::path::PathBuf;
    use std::process::Command;

    use craft_dock::host::{Host, HostConfig, HostEvent};
    use craft_dock::locate::Known;
    use craft_dock::protocol::{Grid, GridPlane, Look, Role, SaveOutcome, UpAxis, ViewState, VisualStyle};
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
        /// The colours and darkness last given to the app (feature `look`).
        look_key: Option<(u64, bool)>,
        /// What the user last copied in the app, for this window's clipboard.
        copied: Option<String>,
        /// The app's runs of SolidCraft's commands, waiting for this frame (feature `commands`).
        guest_runs: Vec<(u64, String, Value)>,
        /// Whether each command offered to the app can run, as last told to it.
        offered_enabled: Option<Vec<craft_dock::commands::Enabled>>,
        /// A design changed while the app's workspace is hidden, and since when it has held still:
        /// it goes to the app once the user pauses ([`DESIGN_SETTLE`]).
        design_pending: Option<(DesignKey, std::time::Instant)>,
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

    pub(super) fn enter(app: &mut SolveApp) -> Result<(), String> {
        let state = &mut app.dock_workspace.desktop;
        if state.hosted.is_some() {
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

    pub(super) fn current_id(app: &SolveApp) -> Option<String> {
        let state = &app.dock_workspace.desktop;
        (state.shown && state.hosted.is_some()).then(|| super::WORKSPACE.to_owned())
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
            "app.dock.run" => {
                let name = v.get("command").and_then(Value::as_str).unwrap_or_default().to_owned();
                let params = v.get("params").cloned().unwrap_or(Value::Null);
                let result = ask_inside(app, "app.dock.run", |host| host.run(&name, params, Some(RUN_WAIT)))?;
                if let Some(reply) = v.as_object_mut() {
                    reply.insert("result".into(), result);
                }
                Ok(v)
            }
            "app.dock.commands" => {
                let commands = ask_inside(app, "app.dock.commands", |host| host.list_commands(Some(LIST_WAIT)))?;
                if let Some(reply) = v.as_object_mut() {
                    reply.insert("commands".into(), commands.get("commands").cloned().unwrap_or(Value::Null));
                }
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
            look_key: None,
            copied: None,
            guest_runs: Vec::new(),
            offered_enabled: None,
            design_pending: None,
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
            if let Some(render_state) = &state.render_state {
                hosted.panel.reset(render_state);
                hosted.ribbon.reset(render_state);
                hosted.layer.reset(render_state);
            }
            log::info!("dock: closed {}", hosted.known.label);
        }
    }

    /// How long `app.dock.run` waits for the inside app's reply; past it the app is told to stop.
    const RUN_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

    /// Run `command` inside the app open in this window and wait for its reply (feature `commands`).
    /// The window waits, as it does for its own commands, granting the app the frames it asks for;
    /// the app answers in a pass of its own, drawn or not. A long job answers at once when started
    /// with `params.wait` false.
    fn ask_inside(app: &mut SolveApp, cmd: &str, ask: impl FnOnce(&mut Host) -> craft_dock::Result<u64>) -> Result<Value, String> {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else {
            return Err(format!("{cmd}: no app is open inside SolidCraft (app.dock.open first)"));
        };
        let label = hosted.known.label;
        let req = ask(&mut hosted.host).map_err(|e| format!("{cmd}: {label}: {e}"))?;
        let mut said = Vec::new();
        let result = loop {
            // The app answers in a pass of its own: while it is shown it waits for the frame it asked
            // for, and this window draws none while it waits here, so grant it.
            hosted.host.begin_frame();
            // Its answer, its timeout's failure, or the failure of the session ending.
            if let Some(result) = take_events_until(hosted, &mut said, Some(req)) {
                break result;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        tell(app, said);
        result.map_err(|e| format!("{cmd}: {e}"))
    }

    /// How long `app.dock.commands` waits for the inside app's catalogue.
    const LIST_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

    /// The commands SolidCraft lets the app inside run (feature `commands`): those that only read,
    /// and those that change only what the user sees (selection and view commands that make no undo
    /// step). Their fixed parts are made once; whether each can run now follows the session.
    fn offered() -> &'static [(&'static solidcraft_engine::CommandSpec, craft_dock::commands::CommandSpec)] {
        static OFFERED: std::sync::OnceLock<Vec<(&'static solidcraft_engine::CommandSpec, craft_dock::commands::CommandSpec)>> =
            std::sync::OnceLock::new();
        OFFERED.get_or_init(|| {
            use craft_dock::commands::{CommandSpec, Effect, Enabled};
            solidcraft_engine::command_specs()
                .into_iter()
                .filter_map(|spec| {
                    let reads = spec.effect == craft_plugin::Effect::Read;
                    let shows = (spec.id.starts_with("select.") || spec.id.starts_with("view.")) && !spec.undoable;
                    (reads || shows).then(|| {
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
        let session = &app.session;
        let enabled: Vec<craft_dock::commands::Enabled> = offered()
            .iter()
            .map(|(spec, _)| match spec.allowed(session) {
                Ok(()) => craft_dock::commands::Enabled::YES,
                Err(reason) => craft_dock::commands::Enabled::no(reason),
            })
            .collect();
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
            let result = app.run(&name, params).map_err(craft_dock::commands::failed);
            let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
            if let Err(e) = hosted.host.answer_run(req, result) {
                log::warn!("dock: the answer to {}'s run of {name} was not sent: {e}", hosted.known.label);
            }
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
        // The app draws its panel only while its workspace shows it; over Design it draws only the
        // layer.
        let shown = state.shown;
        if let Some(hosted) = &mut state.hosted {
            // What the user copied in the app is on this window's clipboard, as its own copies are.
            if let Some(text) = hosted.copied.take() {
                ctx.copy_text(text);
            }
            hosted.host.set_shown(shown);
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
        share_look(app);
        if !shown {
            share_design(app, false);
        }
        tell(app, said);
        let state = &mut app.dock_workspace.desktop;
        if !state.shown
            && let Some(hosted) = &mut state.hosted
        {
            let said = take_events(hosted);
            tell(app, said);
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

    /// SolidCraft's look, as resolved (its theme, the user's accent, the colour vision mode), for the
    /// app inside to take as its own (feature `look`). Built again only when the colours change.
    fn share_look(app: &mut SolveApp) {
        let Some(hosted) = &mut app.dock_workspace.desktop.hosted else { return };
        let tokens = solidcraft_theme::Tokens::get();
        let key = (solidcraft_ui_kit::theme_files::color_key(&tokens), solidcraft_theme::is_dark());
        // Once the app has said hello: before, it is not known whether it takes a look.
        if hosted.look_key == Some(key) || !hosted.host.is_connected() {
            return;
        }
        hosted.host.set_look(&look_of(tokens, key.1));
        hosted.look_key = Some(key);
    }

    /// Every colour of `tokens` by its theme-file name, as `#rrggbbaa` (alpha not premultiplied,
    /// as a theme file writes it).
    fn look_of(mut tokens: solidcraft_theme::Tokens, dark: bool) -> Look {
        let colors = solidcraft_ui_kit::theme_files::keys()
            .into_iter()
            .filter_map(|key| {
                let slot = solidcraft_ui_kit::theme_files::slot(&mut tokens, key)?;
                let hex = slot.iter().map(|c| {
                    let [r, g, b, a] = c.to_srgba_unmultiplied();
                    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
                });
                Some((key.to_owned(), hex.collect()))
            })
            .collect();
        Look { dark, colors }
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

    fn take_events(hosted: &mut Hosted) -> Said {
        let mut said = Vec::new();
        let _ = take_events_until(hosted, &mut said, None);
        said
    }

    /// Take in everything the app sent, adding what it says for the status line to `said`; the
    /// reply to command request `awaited`, once it came, is returned.
    fn take_events_until(hosted: &mut Hosted, said: &mut Said, awaited: Option<u64>) -> Option<Result<Value, String>> {
        let events = hosted.host.poll();
        handle_events(hosted, said, events, awaited)
    }

    /// Handle what the app sent ([`Host::poll`]'s events), adding what it says for the status line
    /// to `said`; the reply to command request `awaited`, when among them, is returned.
    fn handle_events(hosted: &mut Hosted, said: &mut Said, events: Vec<HostEvent>, awaited: Option<u64>) -> Option<Result<Value, String>> {
        let label = hosted.known.label;
        let mut answer = None;
        for event in events {
            match event {
                HostEvent::Connected { app, tool_sets } => {
                    log::info!("dock: {app} is running inside SolidCraft");
                    // Every one of its workspaces, shown as one (its tabs in one row), unless the
                    // opener chose (`app.dock.open {tool_sets}`).
                    if hosted.tool_sets.is_empty() && !tool_sets.is_empty() {
                        hosted.tool_sets = tool_sets.iter().map(|set| set.id.clone()).collect();
                        hosted.host.set_tool_sets(hosted.tool_sets.clone());
                    }
                }
                HostEvent::Exited(reason) => {
                    log::warn!("dock: {} stopped: {reason}", hosted.known.label);
                    hosted.stopped = Some(reason);
                }
                HostEvent::Warning(message) => log::warn!("dock: {message}"),
                HostEvent::View(view) => hosted.view = Some(view),
                HostEvent::LookTaken { result: Err(failure), .. } => log::warn!("dock: {label} kept its own look: {failure}"),
                HostEvent::LookTaken { result: Ok(()), .. } => {}
                HostEvent::Saved { outcome, .. } => {
                    log::info!("dock: {label} answered a save: {outcome:?}");
                    said.push(match outcome {
                        Ok(SaveOutcome::Saved { path }) => (tr!("ui.dock_saved", app = label, path = &path).to_string(), false),
                        Ok(SaveOutcome::Cancelled) => (tr!("ui.dock_save_cancelled", app = label).to_string(), true),
                        Err(failure) => (tr!("ui.dock_save_failed", app = label, reason = &failure.to_string()).to_string(), true),
                    });
                }
                HostEvent::Design { result: Err(failure), .. } => {
                    log::warn!("dock: {label} could not open the design: {failure}");
                    said.push((tr!("ui.dock_design_refused", app = label, reason = &failure.to_string()).to_string(), true));
                }
                HostEvent::Design { result: Ok(()), .. } => log::info!("dock: {label} opened the design"),
                HostEvent::Ran { req, result } if Some(req) == awaited => {
                    answer = Some(result.map_err(|failure| failure.to_string()));
                }
                HostEvent::Ran { req, .. } => log::warn!("dock: {label} answered command request {req}, which nobody waits for"),
                HostEvent::Copied(text) => hosted.copied = Some(text),
                // The app's unsaved work and progress are not shown yet: its own panel shows both.
                HostEvent::Catalogue { req, result } if Some(req) == awaited => {
                    answer = Some(result.map(|catalogue| json!(catalogue)).map_err(|failure| failure.to_string()));
                }
                HostEvent::Catalogue { req, .. } => log::warn!("dock: {label} sent its catalogue for request {req}, which nobody waits for"),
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
                HostEvent::Frame
                | HostEvent::ToolSetsChanged(_)
                | HostEvent::Modified(_)
                | HostEvent::Progress(_)
                | HostEvent::CommandsChanged { .. } => {}
            }
        }
        answer
    }

    pub(super) fn ribbon(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) {
        let state = &mut app.dock_workspace.desktop;
        let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace-ribbon").max_rect(rect));
        child.set_clip_rect(child.clip_rect().intersect(rect));
        if hosted.host.offered_parts().iter().any(|part| part.role == Role::Ribbon) {
            // FieldCraft's ribbon, drawn there by FieldCraft: its tabs and buttons.
            hosted.ribbon.show(&mut child, &mut hosted.host, render_state);
            return;
        }
        // A FieldCraft that cannot draw its ribbon on its own keeps it in its window; this card only
        // gives the way out.
        let label = hosted.known.label;
        let t = solidcraft_theme::Tokens::get();
        let mut close_it = false;
        let mut inner = child.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(t.space_8, 0.0))));
        inner.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close_it = crate::ui_kit::button(ui, tr!("ui.dock_close", app = label), crate::ui_kit::Button::Small).clicked();
        });
        if close_it {
            run_chosen(app, Some(("app.dock.close", json!({}))));
        }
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
        hosted.design = Some(key);
        let label = hosted.known.label;
        match path.map_err(|e| e.to_string()).and_then(|path| hosted.host.set_design(&path, &name, Vec::new()).map_err(|e| e.to_string())) {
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
        if hosted.stopped.is_some() || !hosted.host.offered_parts().iter().any(|part| part.role == Role::Layer3d) {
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
            let _ = handle_events(hosted, &mut said, events, None);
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
        let said = take_events(hosted);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("dock-workspace").max_rect(rect));
        let ui = &mut child;
        let Some(reason) = hosted.stopped.clone() else {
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
}
