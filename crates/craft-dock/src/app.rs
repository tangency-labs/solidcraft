//! A ready-made shell: write an app's interface once and it can run in its own window, host
//! another app in a panel, or be hosted inside another app.
//!
//! This is the "one binary, two modes" rule made concrete. The app implements
//! [`DockableApp::ui`]; [`run`] decides at start-up which mode it is in:
//!
//! - started normally: a window (eframe), the host's bar with its file menu, the app's own
//!   interface, and optionally a partner app opened in a panel;
//! - started by a host (see [`crate::is_docked`]): no window at all, the same interface drawn
//!   into shared textures; a window of its own only while the host has undocked it.

use std::path::PathBuf;
use std::process::Command;

use crate::guest::Guest;
use crate::host::{Host, HostConfig, HostEvent};
use crate::panel::GuestPanel;
use crate::protocol::ToolSet;
use crate::session::AppInfo;
use crate::ui::OffscreenUi;
use crate::{Error, Result};

/// What an app tells its interface code about the mode it is running in.
pub struct AppEnv {
    /// True when drawn inside another app. The app should then leave out its title bar and file
    /// menu: the host owns those. False again while its host has undocked it into a window of its
    /// own ([`crate::undock::undocked`]).
    pub docked: bool,
    /// The tool sets currently shown.
    pub enabled_tool_sets: Vec<String>,
    changed: bool,
}

impl AppEnv {
    pub fn is_enabled(&self, tool_set: &str) -> bool {
        self.enabled_tool_sets.iter().any(|id| id == tool_set)
    }

    /// Switch a tool set on or off from inside the app (the user's own "more tools" choice, or
    /// the app's agent). A docked app reports the change to its host.
    pub fn set_enabled(&mut self, tool_set: &str, enabled: bool) {
        let was = self.is_enabled(tool_set);
        if enabled && !was {
            self.enabled_tool_sets.push(tool_set.to_owned());
            self.changed = true;
        } else if !enabled && was {
            self.enabled_tool_sets.retain(|id| id != tool_set);
            self.changed = true;
        }
    }
}

pub trait DockableApp: 'static {
    fn name(&self) -> &'static str;

    /// Every tool set the app has, for a host (or an agent) to choose from.
    fn tool_sets(&self) -> Vec<ToolSet>;

    /// The sets shown when a host opens the app without naming any: the essentials.
    fn docked_default(&self) -> Vec<String>;

    /// Draw the app. The same code runs standalone and docked.
    fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv);
}

/// Another app this one can open inside itself.
pub struct Partner {
    pub label: String,
    pub executable: PathBuf,
    /// Tool sets to ask the partner for. Empty: its docked default.
    pub tool_sets: Vec<String>,
    /// Open the partner as soon as the window is up, without waiting for the button.
    pub open_at_start: bool,
}

impl Partner {
    /// A known Craft app where [`crate::locate::locate`] finds it on this computer.
    pub fn installed(app: &crate::locate::Known) -> Option<Partner> {
        let executable = crate::locate::locate(app)?;
        Some(Partner { label: app.label.to_owned(), executable, tool_sets: Vec::new(), open_at_start: false })
    }

    /// A partner whose executable sits next to this one (as in a cargo `target` folder).
    pub fn sibling(label: &str, binary: &str) -> Option<Partner> {
        let mut executable = std::env::current_exe().ok()?;
        executable.set_file_name(format!("{binary}{}", std::env::consts::EXE_SUFFIX));
        Some(Partner { label: label.to_owned(), executable, tool_sets: Vec::new(), open_at_start: false })
    }
}

/// Run `app` in whichever mode this process was started in.
pub fn run(app: impl DockableApp, partner: Option<Partner>) -> Result<()> {
    if crate::is_docked() { run_docked(app) } else { run_standalone(app, partner) }
}

// ---------------------------------------------------------------------------------------------
// Docked: no window, draw into the host's panel
// ---------------------------------------------------------------------------------------------

fn run_docked(mut app: impl DockableApp) -> Result<()> {
    // The shell shows the app's own title and menu while its host has it in a window of its own.
    let mut guest = Guest::connect_with(&shell_app(&app), app.tool_sets(), &[crate::undock::UNDOCK], Vec::new(), &crate::guest::default_device)?;
    let mut offscreen = OffscreenUi::new(&guest, egui::ViewportBuilder::default().with_title(app.name()));
    let mut env = AppEnv { docked: true, enabled_tool_sets: app.docked_default(), changed: false };
    crate::handoff::welcomed(&offscreen.ctx, guest.agreed());

    crate::eframe_guest::pace(&mut guest, &mut offscreen, |guest, offscreen, target, _step| {
        // The host's choice; an empty one is the app's own docked default.
        if let Some(enabled) = crate::tool_sets::take_requested(&offscreen.ctx) {
            env.enabled_tool_sets = if enabled.is_empty() { app.docked_default() } else { enabled };
        }
        let output = offscreen.frame(guest, target, |ui| {
            env.docked = !crate::undock::undocked(ui.ctx());
            app.ui(ui, &mut env);
        })?;
        if std::mem::take(&mut env.changed) {
            guest.tool_sets_changed(env.enabled_tool_sets.clone())?;
        }
        // The user's ask to move goes to the host.
        guest.hand_out(&offscreen.ctx)?;
        Ok(crate::eframe_guest::Pass { repaint_delay: output.repaint_delay, close: false, window: output.window })
    })
}

/// Who an app run by this shell is: its name, at this crate's release (the shell's apps are built
/// with it).
fn shell_app(app: &impl DockableApp) -> AppInfo {
    AppInfo::new(app.name(), env!("CARGO_PKG_VERSION"))
}

// ---------------------------------------------------------------------------------------------
// Standalone: a window, and optionally a partner in a panel
// ---------------------------------------------------------------------------------------------

fn run_standalone(app: impl DockableApp, partner: Option<Partner>) -> Result<()> {
    let title = app.name();
    let enabled = app.tool_sets().into_iter().map(|set| set.id).collect();
    let shell = Shell {
        app,
        env: AppEnv { docked: false, enabled_tool_sets: enabled, changed: false },
        partner,
        hosted: None,
        status: String::new(),
        frame_rate: crate::stats::FrameRate::new("host: window frames"),
    };
    // Sharing is written for one backend per platform, so the window must be on that backend
    // (it is also the one SolidCraft picks by default on each).
    let mut options = eframe::NativeOptions::default();
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = crate::surface::BACKEND;
    }
    eframe::run_native(title, options, Box::new(move |_creation| Ok(Box::new(shell) as Box<dyn eframe::App>)))
        .map_err(|e| Error(format!("the window could not start: {e}")))
}

/// A partner running in a panel.
struct Hosted {
    host: Host,
    panel: GuestPanel,
    /// What the guest offered in `session.hello`, once it has said hello.
    offered: Vec<ToolSet>,
    enabled: Vec<String>,
    /// Where the panel was last shown, in screen points: an undocked partner's window opens there.
    panel_at: Option<egui::Rect>,
}

impl Hosted {
    /// Move the partner into a window of its own, where its panel was, or back into the panel.
    fn place(&mut self, docked: bool) -> std::result::Result<(), String> {
        let moved = if docked {
            self.host.session().dock()
        } else {
            self.host.session().undock(self.panel_at.map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()]))
        };
        moved.map(|_| ()).map_err(|e| e.to_string())
    }
}

struct Shell<A> {
    app: A,
    env: AppEnv,
    partner: Option<Partner>,
    hosted: Option<Hosted>,
    status: String,
    frame_rate: crate::stats::FrameRate,
}

impl<A: DockableApp> Shell<A> {
    fn open_partner(&mut self, ctx: &egui::Context, render_state: &egui_wgpu::RenderState) {
        let Some(partner) = &self.partner else { return };
        let config = HostConfig {
            app: shell_app(&self.app),
            // A first guess; the panel reports its real size on the first frame it is shown.
            width: 800,
            height: 600,
            pixels_per_point: ctx.pixels_per_point(),
            dark_mode: ctx.global_style().visuals.dark_mode,
            tool_sets: partner.tool_sets.clone(),
        };
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        match Host::spawn(Command::new(&partner.executable), &render_state.device, &render_state.queue, &render_state.adapter, config, wake) {
            Ok(host) => {
                self.status = format!("Starting {}…", partner.label);
                self.hosted =
                    Some(Hosted { host, panel: GuestPanel::default(), offered: Vec::new(), enabled: partner.tool_sets.clone(), panel_at: None });
            }
            Err(e) => self.status = format!("Could not start {} ({}): {e}", partner.label, partner.executable.display()),
        }
    }

    fn close_partner(&mut self, render_state: &egui_wgpu::RenderState) {
        if let Some(mut hosted) = self.hosted.take() {
            hosted.panel.reset(render_state);
            // Dropping the host asks the guest to close and makes sure it has.
        }
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let Some(hosted) = &mut self.hosted else { return };
        for event in hosted.host.poll() {
            match event {
                HostEvent::Connected { app, tool_sets } => {
                    self.status = format!("{} is running inside {}", app.name, self.app.name());
                    hosted.offered = tool_sets;
                }
                // This shell shows its partner from the start, drawn or not.
                HostEvent::Frame | HostEvent::Drawn => {}
                HostEvent::ToolSetsChanged(enabled) => hosted.enabled = enabled,
                HostEvent::Warning(message) => log::warn!("{message}"),
                HostEvent::Exited(reason) => self.status = format!("The docked app stopped: {reason}"),
                // This shell never asks its partner to save, run anything, share a view or serve its
                // tools.
                HostEvent::Saved { .. }
                | HostEvent::Ran { .. }
                | HostEvent::Design { .. }
                | HostEvent::View(_)
                | HostEvent::LookTaken { .. }
                | HostEvent::KeysTaken { .. }
                | HostEvent::KeyPressed(_)
                | HostEvent::Modified(_)
                | HostEvent::Progress(_)
                | HostEvent::Catalogue { .. }
                | HostEvent::CommandsChanged { .. }
                // The shell offers its partner no commands: its empty catalogue refuses every run.
                | HostEvent::RunRequested { .. }
                | HostEvent::RunCancelled(_)
                | HostEvent::McpTools { .. }
                | HostEvent::McpCalled { .. }
                | HostEvent::McpToolsChanged => {}
                HostEvent::Copied(text) => ctx.copy_text(text),
                // The user's ask from inside the partner, or its window closed: this shell agrees.
                HostEvent::UndockWanted { docked } => {
                    if let Err(e) = hosted.place(docked) {
                        self.status = format!("Could not move the docked app: {e}");
                    }
                }
                HostEvent::UndockClosed => {
                    if let Err(e) = hosted.place(true) {
                        self.status = format!("Could not dock the app: {e}");
                    }
                }
                HostEvent::Undocked { result: Err(failure), .. } => self.status = format!("The app stayed docked: {failure}"),
                HostEvent::Docked { result: Err(failure), .. } => self.status = format!("The app did not dock: {failure}"),
                HostEvent::Undocked { result: Ok(()), .. } | HostEvent::Docked { result: Ok(()), .. } => {}
            }
        }
    }

    /// The bar only a host shows: the one shared file menu, and the controls for the partner.
    fn host_bar(&mut self, ui: &mut egui::Ui, render_state: Option<&egui_wgpu::RenderState>) {
        ui.horizontal(|ui| {
            ui.menu_button("File", |ui| {
                // The host owns these whichever app is in front.
                for item in ["New", "Open…", "Save", "Save As…"] {
                    if ui.button(item).clicked() {
                        self.status = format!("File › {item} (handled by the host)");
                    }
                }
            });
            ui.separator();

            let label = self.partner.as_ref().map(|partner| partner.label.clone());
            match (label, render_state) {
                (Some(label), Some(render_state)) => {
                    if self.hosted.is_none() {
                        if ui.button(format!("Open {label} inside")).clicked() {
                            self.open_partner(ui.ctx(), render_state);
                        }
                    } else {
                        if ui.button(format!("Close {label}")).clicked() {
                            self.close_partner(render_state);
                        }
                        self.partner_place(ui, &label);
                        self.partner_tool_sets(ui);
                    }
                }
                (Some(_), None) => {
                    ui.label("Docking needs the wgpu renderer.");
                }
                (None, _) => {}
            }

            ui.separator();
            ui.label(&self.status);
        });
    }

    /// "Open in own window" while the partner is in the panel, "Dock" while it has a window of its
    /// own (feature `undock`): the host decides where the partner shows.
    fn partner_place(&mut self, ui: &mut egui::Ui, label: &str) {
        let Some(hosted) = &mut self.hosted else { return };
        if !hosted.host.session_ref().is_connected() || !hosted.host.session_ref().speaks(crate::undock::UNDOCK) {
            return;
        }
        let undocked = hosted.host.session_ref().is_undocked();
        let text = if undocked { format!("Dock {label}") } else { "Open in own window".to_owned() };
        if ui.button(text).clicked()
            && let Err(e) = hosted.place(undocked)
        {
            self.status = format!("Could not move {label}: {e}");
        }
    }

    /// One toggle per tool set the guest offered: the host deciding how much of it to show.
    fn partner_tool_sets(&mut self, ui: &mut egui::Ui) {
        let Some(hosted) = &mut self.hosted else { return };
        if hosted.offered.is_empty() {
            return;
        }
        ui.separator();
        ui.label("Show:");
        let mut changed = false;
        for set in &hosted.offered {
            let mut on = hosted.enabled.contains(&set.id);
            if ui.checkbox(&mut on, set.name.as_str()).on_hover_text(set.description.as_str()).changed() {
                if on {
                    hosted.enabled.push(set.id.clone());
                } else {
                    hosted.enabled.retain(|id| *id != set.id);
                }
                changed = true;
            }
        }
        if changed {
            hosted.host.session().set_tool_sets(hosted.enabled.clone());
        }
    }
}

impl<A: DockableApp> eframe::App for Shell<A> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.pump(ui.ctx());
        self.frame_rate.frame(&[]);
        let render_state = frame.wgpu_render_state().cloned();
        if let Some(render_state) = &render_state
            && self.hosted.is_none()
            && self.partner.as_ref().is_some_and(|partner| partner.open_at_start)
        {
            self.open_partner(ui.ctx(), render_state);
            if let Some(partner) = &mut self.partner {
                partner.open_at_start = false;
            }
        }

        egui::Panel::top("craft-dock host bar").show(ui, |ui| self.host_bar(ui, render_state.as_ref()));

        if let (Some(hosted), Some(render_state)) = (&mut self.hosted, render_state.as_ref()) {
            let width = ui.available_width() * 0.6;
            egui::Panel::right("craft-dock guest panel").default_size(width).min_size(200.0).show(ui, |ui| {
                if hosted.host.session_ref().has_exited() {
                    ui.centered_and_justified(|ui| ui.label("The docked app has stopped. Close it and open it again to restart."));
                } else if hosted.host.session_ref().is_undocked() {
                    // None of the guest's surfaces is shown while it has a window of its own.
                    ui.centered_and_justified(|ui| ui.label("The app is in a window of its own."));
                } else {
                    let window = ui.ctx().input(|input| input.viewport().inner_rect);
                    // The window system places windows in its own points, egui's times the zoom.
                    let zoom = ui.ctx().zoom_factor();
                    hosted.panel_at = window.map(|window| {
                        let at = ui.max_rect().translate(window.min.to_vec2());
                        egui::Rect::from_min_max((at.min.to_vec2() * zoom).to_pos2(), (at.max.to_vec2() * zoom).to_pos2())
                    });
                    hosted.panel.show(ui, &mut hosted.host, render_state, &[]);
                }
            });
        }

        egui::CentralPanel::default().show(ui, |ui| self.app.ui(ui, &mut self.env));
    }
}
