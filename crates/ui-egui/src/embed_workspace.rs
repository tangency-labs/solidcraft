//! Another Craft app live inside this window, as its own process (docs/embedding-protocol.md):
//! FieldCraft, in place of the 3D view. `app.embed.open` starts it, `app.embed.close` closes it;
//! the engine only checks and echoes them (`cmd/embed.rs`). The app draws into textures it shares
//! with this window's GPU device, and gets the pointer and keys over the panel it fills.
//!
//! Desktop only: the web has no child processes.

use serde_json::Value;

use crate::SolveApp;

#[derive(Default)]
pub struct State {
    #[cfg(not(target_arch = "wasm32"))]
    desktop: desktop::State,
}

/// Whether another app fills the central area.
pub fn active(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.embed_workspace.desktop.hosted.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// The window's GPU device, which the other app's textures are opened on.
pub(crate) fn adopt(app: &mut SolveApp, render_state: &egui_wgpu::RenderState) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.embed_workspace.desktop.render_state = Some(render_state.clone());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, render_state);
}

/// Carry out a checked `app.embed.*` command (`v`: the engine's echo of its parameters) and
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

/// Fill `ui` with the other app. Call every frame while [`active`].
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::show(app, ui);
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ui);
}

/// Keep the window's context, so the other app's messages can wake it from their own thread.
pub(crate) fn set_context(app: &mut SolveApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    if app.embed_workspace.desktop.ctx.is_none() {
        app.embed_workspace.desktop.ctx = Some(ctx.clone());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::path::PathBuf;
    use std::process::Command;

    use craft_embed::host::{Host, HostConfig, HostEvent};
    use craft_embed::locate::Known;
    use craft_embed::ui::GuestPanel;
    use serde_json::{Value, json};
    use solidcraft_engine::schema::embed::EmbedApp;

    use crate::SolveApp;

    #[derive(Default)]
    pub(super) struct State {
        pub(super) render_state: Option<egui_wgpu::RenderState>,
        pub(super) ctx: Option<egui::Context>,
        pub(super) hosted: Option<Hosted>,
    }

    pub(super) struct Hosted {
        which: EmbedApp,
        known: Known,
        tool_sets: Vec<String>,
        host: Host,
        panel: GuestPanel,
        /// Why the app stopped, once it has.
        stopped: Option<String>,
    }

    fn known(which: EmbedApp) -> Known {
        match which {
            EmbedApp::Fieldcraft => craft_embed::locate::FIELDCRAFT,
        }
    }

    pub(super) fn command(app: &mut SolveApp, command: &str, mut v: Value) -> Result<Value, String> {
        match command {
            "app.embed.open" => {
                let which: EmbedApp = serde_json::from_value(v.get("app").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                let tool_sets: Vec<String> = serde_json::from_value(v.get("tool_sets").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                let program = open(app, which, tool_sets)?;
                if let Some(reply) = v.as_object_mut() {
                    reply.insert("running".into(), json!(true));
                    reply.insert("program".into(), json!(program.display().to_string()));
                }
                Ok(v)
            }
            "app.embed.close" => {
                close(app);
                Ok(v)
            }
            other => Err(format!("{other}: not an embedding command")),
        }
    }

    /// Start `known` inside this window, replacing an app already open there.
    fn open(app: &mut SolveApp, which: EmbedApp, tool_sets: Vec<String>) -> Result<PathBuf, String> {
        let known = known(which);
        let state = &mut app.embed_workspace.desktop;
        let render_state =
            state.render_state.clone().ok_or_else(|| format!("app.embed.open: {} needs the GPU renderer, which this window is not using", known.label))?;
        let ctx = state.ctx.clone().ok_or_else(|| "app.embed.open: the window is not up yet".to_owned())?;
        let program = craft_embed::locate::locate(&known)
            .ok_or_else(|| format!("app.embed.open: {} is not installed (set {} to its program to use a build of your own)", known.label, known.env))?;
        close(app);
        let config = HostConfig {
            // A first guess; the panel tells the app its real size on the first frame it shows.
            width: 800,
            height: 600,
            pixels_per_point: ctx.pixels_per_point(),
            dark_mode: ctx.global_style().visuals.dark_mode,
            tool_sets: tool_sets.clone(),
        };
        let wake = move || ctx.request_repaint();
        let host = Host::spawn(Command::new(&program), &render_state.device, &render_state.queue, &render_state.adapter, config, wake)
            .map_err(|e| format!("app.embed.open: could not start {} ({}): {e}", known.label, program.display()))?;
        log::info!("embed: started {} from {}", known.label, program.display());
        app.embed_workspace.desktop.hosted = Some(Hosted { which, known, tool_sets, host, panel: GuestPanel::default(), stopped: None });
        Ok(program)
    }

    /// Close the app open inside this window, if any. Dropping the host asks it to close (it keeps
    /// its unsaved changes for recovery) and makes sure it has.
    fn close(app: &mut SolveApp) {
        let state = &mut app.embed_workspace.desktop;
        if let Some(mut hosted) = state.hosted.take() {
            if let Some(render_state) = &state.render_state {
                hosted.panel.reset(render_state);
            }
            log::info!("embed: closed {}", hosted.known.label);
        }
    }

    pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
        let state = &mut app.embed_workspace.desktop;
        let (Some(hosted), Some(render_state)) = (&mut state.hosted, &state.render_state) else { return };
        for event in hosted.host.poll() {
            match event {
                HostEvent::Connected { app, .. } => log::info!("embed: {app} is running inside SolidCraft"),
                HostEvent::Exited(reason) => {
                    log::warn!("embed: {} stopped: {reason}", hosted.known.label);
                    hosted.stopped = Some(reason);
                }
                HostEvent::Warning(message) => log::warn!("embed: {message}"),
                HostEvent::Frame | HostEvent::ToolSetsChanged(_) => {}
            }
        }
        let Some(reason) = hosted.stopped.clone() else {
            hosted.panel.show(ui, &mut hosted.host, render_state);
            return;
        };
        let label = hosted.known.label;
        let again = json!({"app": hosted.which, "tool_sets": hosted.tool_sets});
        let mut chosen = None;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3.0);
            ui.label(tr!("ui.embed_stopped", app = label, reason = &reason));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if crate::ui_kit::button(ui, tr!("ui.embed_restart", app = label), crate::ui_kit::Button::Primary).clicked() {
                    chosen = Some(("app.embed.open", again));
                }
                if crate::ui_kit::button(ui, tr!("ui.embed_close", app = label), crate::ui_kit::Button::Normal).clicked() {
                    chosen = Some(("app.embed.close", json!({})));
                }
            });
        });
        // Through the command, so a click and an agent take one path.
        if let Some((command, params)) = chosen
            && let Err(error) = app.run(command, params)
        {
            app.set_status(error, true);
        }
    }
}
