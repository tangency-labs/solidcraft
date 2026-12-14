//! Run a real `eframe::App` as a guest: the app a window would run, drawn into the host's panel.
//!
//! The app is made by the same creator function its window uses, from an `eframe::CreationContext`
//! whose `wgpu_render_state` is the guest's device and this crate's renderer, and each pass calls
//! `raw_input_hook`, then `logic` and `ui` inside one egui pass, as eframe and SolidCraft's own
//! runner do. The pass is drawn with the window's renderer options (MSAA sample count, depth
//! format), so the app's paint callbacks (a 3D view) find the render pass they were built for.
//!
//! Child viewports (pop-out windows) are drawn inside the panel (`Context::set_embed_viewports`):
//! a guest has no windows of its own.

use std::time::{Duration, Instant};

use crate::guest::{DeviceDescriptor, Guest, GuestEvent};
use crate::protocol::{Surface, ToolSet};
use crate::session::{AppInfo, Reason};
use crate::ui::OffscreenUi;
use crate::{Error, Result};

/// How the guest draws: what the app's window would be given.
#[derive(Clone, Default)]
pub struct Options {
    /// The window's renderer options: MSAA sample count, depth and stencil format, dithering.
    pub renderer: egui_wgpu::RendererOptions,
    /// The window's device description (`WgpuSetupCreateNew::device_descriptor`), when the app
    /// needs GPU features or limits beyond wgpu's defaults.
    pub device: Option<DeviceDescriptor>,
    /// The app saves when the user saves in the host (feature `document`): it takes the requests
    /// with [`crate::document::take_save_request`] and answers each, and says whether it has unsaved
    /// work with [`crate::document::set_modified`].
    pub document: bool,
    /// The parts of its interface the app can draw on their own for the host to place (feature
    /// `surfaces`), each drawn with [`crate::surfaces::show`].
    pub parts: Vec<crate::protocol::Part>,
    /// The app has a catalogue of commands the host may run, and may run the host's (feature
    /// `commands`): it publishes it with [`crate::commands::publish`], takes the host's runs with
    /// [`crate::commands::take_runs`] and answers each.
    pub commands: bool,
    /// The app takes the host's design as its geometry (feature `design`): it takes the messages
    /// with [`crate::design::take_requests`] and answers each.
    pub design: bool,
    /// The app's viewport shows the host's view and reports the user's changes (feature `view`),
    /// with [`crate::view::take`] and [`crate::view::report`].
    pub view: bool,
    /// The app takes the host's look as its own (feature `look`): it takes it with
    /// [`crate::look::take`] and answers with [`crate::look::answer`].
    pub look: bool,
    /// The app serves its MCP tools to the host's agents (feature `mcp`): it installs them with
    /// [`crate::mcp::serve`] when it is made, and says when they change with
    /// [`crate::mcp::tools_changed`].
    pub mcp: bool,
}

/// The app a window would run, made from the creation context.
pub type Creator<'a> =
    Box<dyn FnOnce(&eframe::CreationContext<'_>) -> std::result::Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> + 'a>;

/// Connect to the host that started this process as `app` and run the app in its panel until the
/// host closes it or the app closes itself.
pub fn run(app: &AppInfo, tool_sets: Vec<ToolSet>, options: Options, creator: Creator<'_>) -> Result<()> {
    let mut features = Vec::new();
    if options.document {
        features.push(crate::protocol::DOCUMENT);
    }
    if !options.parts.is_empty() {
        features.push(crate::protocol::SURFACES);
        features.push(crate::protocol::POPUPS);
    }
    if options.commands {
        features.push(crate::protocol::COMMANDS);
    }
    if options.design {
        features.push(crate::protocol::DESIGN);
    }
    if options.view {
        features.push(crate::protocol::VIEW);
    }
    if options.look {
        features.push(crate::protocol::LOOK);
    }
    if options.mcp {
        features.push(crate::mcp::MCP);
    }
    if options.parts.iter().any(|part| part.role == crate::protocol::Role::Layer3d) {
        features.push(crate::protocol::LAYER3D);
    }
    let default_device = |_: &wgpu::Adapter| wgpu::DeviceDescriptor { label: Some("craft-dock guest"), ..Default::default() };
    let parts = options.parts.clone();
    let mut guest = match &options.device {
        Some(device) => Guest::connect_with(app, tool_sets, &features, parts, device.as_ref())?,
        None => Guest::connect_with(app, tool_sets, &features, parts, &default_device)?,
    };
    let mut offscreen = OffscreenUi::with_options(&guest, options.renderer);
    offscreen.ctx.set_embed_viewports(true);
    let render_state = offscreen.render_state(&guest);
    // The app's other threads ask for a pass with it ([`waker`]): a tool call that waits for the window.
    offscreen.ctx.data_mut(|data| data.insert_temp(waker_id(), guest.waker()));

    let mut creation = eframe::CreationContext::_new_kittest(offscreen.ctx.clone());
    creation.wgpu_render_state = Some(render_state.clone());
    let mut app = match creator(&creation) {
        Ok(app) => app,
        Err(e) => {
            guest.goodbye(Reason::Crashed);
            return Err(Error(format!("the app could not start: {e}")));
        }
    };
    if let Some(tools) = crate::mcp::installed(&offscreen.ctx) {
        guest.serve_mcp(tools);
    }
    let mut frame = eframe::Frame::_new_kittest();
    frame.wgpu_render_state = Some(render_state);
    // The last `document.modified` sent: it is sent when that changes.
    let mut modified = false;

    let result = pace(&mut guest, &mut offscreen, |guest, offscreen, index, step| {
        let close = step.closing;
        crate::document::give(&offscreen.ctx, step.saves);
        crate::commands::context::give(&offscreen.ctx, step.runs);
        crate::design::give(&offscreen.ctx, step.designs);
        if let Some(enabled) = step.tool_sets {
            crate::tool_sets::give(&offscreen.ctx, enabled);
        }
        let clear = app.clear_color(&offscreen.ctx.global_style().visuals);
        // The placed parts are drawn in every pass but the closing one, also while the host hides
        // the panel (no `index`): a 3D layer over the host's own view.
        let output = offscreen.frame_with_parts(guest, index, !close, clear, |ctx, mut input| {
            if close {
                input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            }
            app.raw_input_hook(ctx, &mut input);
            ctx.run_ui(input, |ui| {
                app.logic(ui.ctx(), &mut frame);
                app.ui(ui, &mut frame);
            })
        })?;
        if crate::mcp::take_changed(&offscreen.ctx) {
            guest.mcp_tools_changed()?;
        }
        for (req, outcome) in crate::document::answers(&offscreen.ctx) {
            guest.saved(req, outcome)?;
        }
        if let Some(now) = crate::document::modified(&offscreen.ctx)
            && now != modified
        {
            modified = now;
            guest.modified(now)?;
        }
        // The catalogue first: a run that comes after this pass is checked against it.
        if let Some(catalogue) = crate::commands::context::published(&offscreen.ctx) {
            guest.publish_catalogue(catalogue)?;
        }
        let (answers, progress) = crate::commands::context::answers(&offscreen.ctx);
        for (req, result) in answers {
            guest.ran(req, result)?;
        }
        for progress in progress {
            guest.progress(progress);
        }
        guest.flush_progress()?;
        for (req, result) in crate::design::answers(&offscreen.ctx) {
            guest.design_answer(req, result)?;
        }
        if let Some(view) = crate::view::reported(&offscreen.ctx) {
            guest.view_changed(view)?;
        }
        for (req, result) in crate::look::answers(&offscreen.ctx) {
            guest.look_taken(req, result)?;
        }
        if let Some(text) = output.copied {
            guest.copied(text)?;
        }
        Ok(Pass { repaint_delay: output.repaint_delay, close: output.commands.contains(&egui::ViewportCommand::Close) })
    });
    app.on_exit();
    if result.is_err() {
        guest.goodbye(Reason::Crashed);
    }
    result
}

fn waker_id() -> egui::Id {
    egui::Id::unique("craft_dock::eframe_guest::waker")
}

/// For an app run by [`run`]: what its other threads call to have the app run a pass, also while
/// the host shows no frames of it (a tool call that waits for the window's work). `None` outside
/// a guest.
pub fn waker(ctx: &egui::Context) -> Option<crate::guest::Waker> {
    ctx.data(|data| data.get_temp::<crate::guest::Waker>(waker_id()))
}

/// What the host asked for since the last frame, handed to the frame that answers it.
pub(crate) struct Step {
    /// The host asked the app to close: this is its last pass, in which it sees a close request.
    pub closing: bool,
    /// The host's new choice of tool sets, when it changed.
    pub tool_sets: Option<Vec<String>>,
    /// The saves the host asked for (feature `document`), by request.
    pub saves: Vec<u64>,
    /// The commands the host asked the app to run (feature `commands`).
    pub runs: Vec<crate::commands::RunRequest>,
    /// What the host said about its design (feature `design`).
    pub designs: Vec<crate::design::DesignRequest>,
}

/// What one drawn frame asked for.
pub(crate) struct Pass {
    pub repaint_delay: Duration,
    /// The app closed itself.
    pub close: bool,
}

/// How long to wait for a texture to come back when the host holds all of them.
const TEXTURE_WAIT: Duration = Duration::from_millis(4);
/// The longest the guest sleeps with nothing to do, so a missed wake-up cannot stall it.
const IDLE: Duration = Duration::from_millis(250);

/// The guest's frame loop, paced by the host: when something changed, the guest asks for a frame
/// (`frame.request`) and draws when the host answers (`frame.next`), once per host frame. Only the
/// first frame is drawn unasked, so the panel has something to show.
///
/// `draw` draws frame `index` with what the host asked for since the last one ([`Step`]). When the
/// host closes (or is gone), `draw` runs once more with no texture and `Step::closing`: the app
/// sees the close request and can keep its work, and nothing is drawn, so no texture is needed;
/// then the host's `session.close` is answered. The app closing itself says `session.goodbye`.
pub(crate) fn pace(
    guest: &mut Guest,
    offscreen: &mut OffscreenUi,
    mut draw: impl FnMut(&mut Guest, &mut OffscreenUi, Option<usize>, Step) -> Result<Pass>,
) -> Result<()> {
    let mut tool_sets = None;
    let mut saves = Vec::new();
    let mut runs = Vec::new();
    let mut designs = Vec::new();
    let mut changed = true;
    // Another thread asked for a pass: it runs even when no frame can be drawn.
    let mut woken = false;
    let mut may_draw = true;
    let mut requested = false;
    let mut closing = false;
    let mut repaint_at: Option<Instant> = None;
    let mut frame_rate = crate::stats::FrameRate::new("guest: frames drawn");
    // A frame can be drawn when the panel has a free texture, or when the host hides the panel and
    // only the placed parts are drawn.
    let drawable = |guest: &Guest| !guest.panel_shown() || guest.acquire().is_some();
    // The first pass comes before anything the host sent is read: it shows the app's state as it
    // starts, its catalogue among it, which the host's first requests are then checked against.
    let mut first = true;
    loop {
        // Ask before waiting: the answer is what ends the wait.
        if changed && !may_draw && !requested {
            guest.request_frame()?;
            requested = true;
        }
        let ready = changed && may_draw;
        // The earliest of a repaint egui asked for and the textures' trim.
        let wake = [repaint_at, guest.trim_due()].into_iter().flatten().min();
        let timeout = match (ready, wake) {
            (true, _) if drawable(guest) => Duration::ZERO,
            // Every texture is with the host: wait for a release rather than spin.
            (true, _) => TEXTURE_WAIT,
            (false, Some(at)) => at.saturating_duration_since(Instant::now()).min(IDLE),
            (false, None) => IDLE,
        };
        let events = if std::mem::take(&mut first) { Vec::new() } else { guest.wait(timeout) };
        for event in events {
            match event {
                GuestEvent::Close => closing = true,
                GuestEvent::Resized { clear } => {
                    crate::surfaces::give_clear(&offscreen.ctx, clear);
                    changed = true;
                }
                GuestEvent::Input { events, focused, surface } => {
                    offscreen.push_input_on(surface, events, focused);
                    changed = true;
                }
                // A part now drawn on its own, or back inside the panel: both need a new frame.
                GuestEvent::PartPlaced(_) => changed = true,
                // Input the part had not taken yet is not for any surface now.
                GuestEvent::PartRemoved(role) => {
                    offscreen.forget_input(Surface::Part(role));
                    offscreen.forget_input(Surface::Popups(role));
                    changed = true;
                }
                GuestEvent::ToolSets(enabled) => {
                    tool_sets = Some(enabled);
                    changed = true;
                }
                GuestEvent::FrameNext => {
                    may_draw = true;
                    requested = false;
                }
                GuestEvent::Save { req } => {
                    saves.push(req);
                    changed = true;
                }
                GuestEvent::Run { req, command, params, origin, roots } => {
                    runs.push(crate::commands::RunRequest { req, command, params, origin, roots });
                    changed = true;
                }
                // Not taken yet (still queued here, or in the app's context): answered here; the app
                // stops one it has and answers it.
                GuestEvent::CancelRun(req) => {
                    let queued = runs.len();
                    runs.retain(|run: &crate::commands::RunRequest| run.req != req);
                    if runs.len() != queued || crate::commands::context::cancel(&offscreen.ctx, req) {
                        guest.cancelled(req)?;
                    }
                    changed = true;
                }
                GuestEvent::Design(request) => {
                    designs.push(request);
                    changed = true;
                }
                // A new camera grants a frame, as `frame.next` does: the layer for it is drawn at once.
                GuestEvent::Camera(camera) => {
                    crate::surfaces::give_camera(&offscreen.ctx, camera);
                    changed = true;
                    may_draw = true;
                    requested = false;
                }
                GuestEvent::Shown(_) => changed = true,
                GuestEvent::View(view) => {
                    crate::view::give(&offscreen.ctx, view);
                    changed = true;
                }
                GuestEvent::Look { req, look } => {
                    // A look the app had not taken yet is replaced: the newer one is installed.
                    if let Some(replaced) = crate::look::give(&offscreen.ctx, req, look) {
                        guest.look_replaced(replaced)?;
                    }
                    changed = true;
                }
                // Withdrawn before the app took it: answered here. One the app has is its to answer.
                GuestEvent::Cancel(req) => {
                    let before = saves.len() + designs.len();
                    saves.retain(|save| *save != req);
                    designs.retain(|design: &crate::design::DesignRequest| design.req() != Some(req));
                    let queued = saves.len() + designs.len() != before;
                    if queued || crate::look::withdraw(&offscreen.ctx, req) {
                        guest.cancelled(req)?;
                    }
                }
                GuestEvent::Wake => {
                    woken = true;
                    changed = true;
                }
            }
        }
        if closing {
            let step = Step {
                closing: true,
                tool_sets: tool_sets.take(),
                saves: std::mem::take(&mut saves),
                runs: std::mem::take(&mut runs),
                designs: std::mem::take(&mut designs),
            };
            draw(guest, offscreen, None, step)?;
            guest.closed();
            return Ok(());
        }
        // A save, a command or another thread's work is due even while the panel is hidden, when no
        // `frame.next` comes: a pass that draws nothing hands it to the app. (A save that needs a
        // file chosen in the panel waits until the panel shows.)
        let woke = std::mem::take(&mut woken);
        let due = woke || !saves.is_empty() || !runs.is_empty() || !designs.is_empty();
        if due && !(changed && may_draw && drawable(guest)) {
            let step = Step {
                closing: false,
                tool_sets: tool_sets.take(),
                saves: std::mem::take(&mut saves),
                runs: std::mem::take(&mut runs),
                designs: std::mem::take(&mut designs),
            };
            let pass = draw(guest, offscreen, None, step)?;
            if pass.close {
                guest.goodbye(Reason::Closed);
                return Ok(());
            }
        }
        if repaint_at.is_some_and(|at| Instant::now() >= at) {
            repaint_at = None;
            changed = true;
        }
        // Exact-size textures once the panel has settled: their first frame is drawn for the host.
        if guest.trim_textures()? {
            changed = true;
        }
        if changed && !may_draw && !requested {
            guest.request_frame()?;
            requested = true;
        }
        if !(changed && may_draw) {
            continue;
        }
        // A hidden panel is not drawn: only the placed parts are.
        let index = match (guest.panel_shown(), guest.acquire()) {
            (false, _) => None,
            (true, Some(index)) => Some(index),
            (true, None) => continue,
        };

        let started = Instant::now();
        let step = Step {
            closing: false,
            tool_sets: tool_sets.take(),
            saves: std::mem::take(&mut saves),
            runs: std::mem::take(&mut runs),
            designs: std::mem::take(&mut designs),
        };
        let pass = draw(guest, offscreen, index, step)?;
        frame_rate.frame(&[("frame", started.elapsed()), ("on the GPU, from submission", guest.last_gpu_time())]);
        if pass.close {
            guest.goodbye(Reason::Closed);
            return Ok(());
        }
        may_draw = false;
        // egui asks for its next pass now (an animation) or after a delay (a blinking cursor, a
        // tooltip); either way the frame is asked of the host when it is due.
        changed = pass.repaint_delay.is_zero();
        repaint_at = (!changed && pass.repaint_delay < Duration::from_secs(3600)).then(|| started + pass.repaint_delay);
    }
}
