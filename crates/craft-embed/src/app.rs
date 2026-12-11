//! A ready-made shell: write an app's interface once and it can run in its own window, host
//! another app in a panel, or be hosted inside another app.
//!
//! This is the "one binary, two modes" rule made concrete. The app implements
//! [`EmbeddableApp::ui`]; [`run`] decides at start-up which mode it is in:
//!
//! - started normally: a window (eframe), the host's bar with its file menu, the app's own
//!   interface, and optionally a partner app opened in a panel;
//! - started by a host (see [`crate::is_embedded`]): no window at all, the same interface drawn
//!   into shared textures.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::guest::{Guest, GuestEvent};
use crate::host::{Host, HostConfig, HostEvent};
use crate::protocol::ToolSet;
use crate::ui::{GuestPanel, OffscreenUi};
use crate::{Error, Result};

/// What an app tells its interface code about the mode it is running in.
pub struct AppEnv {
    /// True when drawn inside another app. The app should then leave out its title bar and file
    /// menu: the host owns those.
    pub embedded: bool,
    /// The tool sets currently shown.
    pub enabled_tool_sets: Vec<String>,
    changed: bool,
}

impl AppEnv {
    pub fn is_enabled(&self, tool_set: &str) -> bool {
        self.enabled_tool_sets.iter().any(|id| id == tool_set)
    }

    /// Switch a tool set on or off from inside the app (the user's own "more tools" choice, or
    /// the app's agent). An embedded app reports the change to its host.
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

pub trait EmbeddableApp: 'static {
    fn name(&self) -> &'static str;

    /// Every tool set the app has, for a host (or an agent) to choose from.
    fn tool_sets(&self) -> Vec<ToolSet>;

    /// The sets shown when a host opens the app without naming any: the essentials.
    fn embedded_default(&self) -> Vec<String>;

    /// Draw the app. The same code runs standalone and embedded.
    fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv);
}

/// Another app this one can open inside itself.
pub struct Partner {
    pub label: String,
    pub executable: PathBuf,
    /// Tool sets to ask the partner for. Empty: its embedded default.
    pub tool_sets: Vec<String>,
    /// Open the partner as soon as the window is up, without waiting for the button.
    pub open_at_start: bool,
}

impl Partner {
    /// A partner whose executable sits next to this one (as in a cargo `target` folder).
    pub fn sibling(label: &str, binary: &str) -> Option<Partner> {
        let mut executable = std::env::current_exe().ok()?;
        executable.set_file_name(format!("{binary}{}", std::env::consts::EXE_SUFFIX));
        Some(Partner { label: label.to_owned(), executable, tool_sets: Vec::new(), open_at_start: false })
    }
}

/// Run `app` in whichever mode this process was started in.
pub fn run(app: impl EmbeddableApp, partner: Option<Partner>) -> Result<()> {
    if crate::is_embedded() { run_embedded(app) } else { run_standalone(app, partner) }
}

// ---------------------------------------------------------------------------------------------
// Embedded: no window, draw into the host's panel
// ---------------------------------------------------------------------------------------------

/// The longest the guest sleeps with nothing to do, so a missed wake-up cannot stall it.
const IDLE: Duration = Duration::from_millis(250);
/// How long to wait for a texture to come back when the host holds all of them.
const TEXTURE_WAIT: Duration = Duration::from_millis(4);

fn run_embedded(mut app: impl EmbeddableApp) -> Result<()> {
    let mut guest = Guest::connect(app.name(), app.tool_sets())?;
    let mut offscreen = OffscreenUi::new(&guest);
    let enabled = if guest.requested_tool_sets.is_empty() { app.embedded_default() } else { guest.requested_tool_sets.clone() };
    let mut env = AppEnv { embedded: true, enabled_tool_sets: enabled, changed: false };

    // Frames are paced by the host: when something changed, the guest asks for a frame
    // (`RequestFrame`) and draws when the host answers (`DrawNext`), once per host frame. Only the
    // first frame is drawn unasked, so the panel has something to show.
    let mut changed = true;
    let mut may_draw = true;
    let mut requested = false;
    let mut repaint_at: Option<Instant> = None;
    let mut frame_rate = crate::stats::FrameRate::new("guest: frames drawn");
    loop {
        // Ask before waiting: the answer is what ends the wait.
        if changed && !may_draw && !requested {
            guest.request_frame()?;
            requested = true;
        }
        let now = Instant::now();
        let ready = changed && may_draw;
        let timeout = match (ready, repaint_at) {
            (true, _) if guest.acquire().is_some() => Duration::ZERO,
            // Every texture is with the host: wait for a release rather than spin.
            (true, _) => TEXTURE_WAIT,
            (false, Some(at)) => at.saturating_duration_since(now).min(IDLE),
            (false, None) => IDLE,
        };
        for event in guest.wait(timeout) {
            match event {
                GuestEvent::Close => {
                    // A real app writes its recovery copy here before leaving.
                    guest.goodbye();
                    return Ok(());
                }
                GuestEvent::Resized => changed = true,
                GuestEvent::Input { events, focused } => {
                    offscreen.push_input(events, focused);
                    changed = true;
                }
                GuestEvent::ToolSets(enabled) => {
                    env.enabled_tool_sets = enabled;
                    changed = true;
                }
                GuestEvent::DrawNext => {
                    may_draw = true;
                    requested = false;
                }
            }
        }
        if repaint_at.is_some_and(|at| Instant::now() >= at) {
            repaint_at = None;
            changed = true;
        }
        if changed && !may_draw && !requested {
            guest.request_frame()?;
            requested = true;
        }
        if !(changed && may_draw) {
            continue;
        }
        let Some(index) = guest.acquire() else { continue };

        let started = Instant::now();
        let delay = offscreen.frame(&mut guest, index, |ui| app.ui(ui, &mut env))?;
        let took = started.elapsed();
        frame_rate.frame(&[("frame", took), ("of it waiting for the GPU", guest.last_gpu_wait)]);
        may_draw = false;
        // egui asks for its next pass now (an animation) or after a delay (a blinking cursor, a
        // tooltip); either way the frame is asked of the host when it is due.
        changed = delay.is_zero();
        repaint_at = (!changed && delay < Duration::from_secs(3600)).then(|| started + delay);

        if std::mem::take(&mut env.changed) {
            guest.tool_sets_changed(env.enabled_tool_sets.clone())?;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Standalone: a window, and optionally a partner in a panel
// ---------------------------------------------------------------------------------------------

fn run_standalone(app: impl EmbeddableApp, partner: Option<Partner>) -> Result<()> {
    let title = app.name();
    let enabled = app.tool_sets().into_iter().map(|set| set.id).collect();
    let shell = Shell {
        app,
        env: AppEnv { embedded: false, enabled_tool_sets: enabled, changed: false },
        partner,
        hosted: None,
        status: String::new(),
        frame_rate: crate::stats::FrameRate::new("host: window frames"),
    };
    // Sharing is written for one backend per platform, so the window must be on that backend
    // (it is also the one SolidCraft picks by default on each).
    let mut options = eframe::NativeOptions::default();
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = required_backend();
    }
    eframe::run_native(title, options, Box::new(move |_creation| Ok(Box::new(shell) as Box<dyn eframe::App>)))
        .map_err(|e| Error(format!("the window could not start: {e}")))
}

fn required_backend() -> egui_wgpu::wgpu::Backends {
    if cfg!(windows) {
        egui_wgpu::wgpu::Backends::DX12
    } else if cfg!(target_vendor = "apple") {
        egui_wgpu::wgpu::Backends::METAL
    } else {
        egui_wgpu::wgpu::Backends::VULKAN
    }
}

/// A partner running in a panel.
struct Hosted {
    host: Host,
    panel: GuestPanel,
    /// What the guest offered in `Hello`, once it has said hello.
    offered: Vec<ToolSet>,
    enabled: Vec<String>,
}

struct Shell<A> {
    app: A,
    env: AppEnv,
    partner: Option<Partner>,
    hosted: Option<Hosted>,
    status: String,
    frame_rate: crate::stats::FrameRate,
}

impl<A: EmbeddableApp> Shell<A> {
    fn open_partner(&mut self, ctx: &egui::Context, render_state: &egui_wgpu::RenderState) {
        let Some(partner) = &self.partner else { return };
        let config = HostConfig {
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
                self.hosted = Some(Hosted { host, panel: GuestPanel::default(), offered: Vec::new(), enabled: partner.tool_sets.clone() });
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

    fn pump(&mut self) {
        let Some(hosted) = &mut self.hosted else { return };
        for event in hosted.host.poll() {
            match event {
                HostEvent::Connected { app, tool_sets } => {
                    self.status = format!("{app} is running inside {}", self.app.name());
                    hosted.offered = tool_sets;
                }
                HostEvent::Frame => {}
                HostEvent::ToolSetsChanged(enabled) => hosted.enabled = enabled,
                HostEvent::Warning(message) => log::warn!("{message}"),
                HostEvent::Exited(reason) => self.status = format!("The embedded app stopped: {reason}"),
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
                        self.partner_tool_sets(ui);
                    }
                }
                (Some(_), None) => {
                    ui.label("Embedding needs the wgpu renderer.");
                }
                (None, _) => {}
            }

            ui.separator();
            ui.label(&self.status);
        });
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
            hosted.host.set_tool_sets(hosted.enabled.clone());
        }
    }
}

impl<A: EmbeddableApp> eframe::App for Shell<A> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.pump();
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

        egui::Panel::top("craft-embed host bar").show(ui, |ui| self.host_bar(ui, render_state.as_ref()));

        if let (Some(hosted), Some(render_state)) = (&mut self.hosted, render_state.as_ref()) {
            let width = ui.available_width() * 0.6;
            egui::Panel::right("craft-embed guest panel").default_size(width).min_size(200.0).show(ui, |ui| {
                if hosted.host.has_exited() {
                    ui.centered_and_justified(|ui| ui.label("The embedded app has stopped. Close it and open it again to restart."));
                } else {
                    hosted.panel.show(ui, &mut hosted.host, render_state);
                }
            });
        }

        egui::CentralPanel::default().show(ui, |ui| self.app.ui(ui, &mut self.env));
    }
}
