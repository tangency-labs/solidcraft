//! Run a real `eframe::App` as a guest: the app a window would run, drawn into the host's panel.
//!
//! The app is made by the same creator function its window uses, from an `eframe::CreationContext`
//! whose `wgpu_render_state` is the guest's device and this crate's renderer, and each pass calls
//! `raw_input_hook`, then `logic` and `ui` inside one egui pass, as eframe and SolidCraft's own
//! runner do. The pass is drawn with the window's renderer options (MSAA sample count, depth
//! format), so the app's paint callbacks (a 3D view) find the render pass they were built for.
//!
//! Child viewports (pop-out windows) are drawn inside the panel (`Context::set_embed_viewports`).
//! The guest's one window of its own is the one it shows its whole interface in while undocked
//! ([`OffscreenUi::undock`]).

use std::time::{Duration, Instant};

use crate::envelope::Failure;
use crate::guest::{DeviceDescriptor, Guest, GuestEvent};
use crate::protocol::{Surface, ToolSet, codes};
use crate::session::{AppInfo, Reason};
use crate::ui::{OffscreenUi, Target, WindowFrame};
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
    /// The host can move the app into a window of its own and back (feature `undock`): undocked
    /// ([`crate::undock::undocked`]) it shows its own title, menu and status bar, and a way back
    /// into the host that asks with [`crate::undock::ask`].
    pub undock: bool,
    /// The window the app has on its own (its `NativeOptions::viewport`: title, decorations, app
    /// id, icon, sizes), from the same constructor: undocked, it shows in that window, as it would
    /// alone. Its title is the app's name when it names none.
    pub window: egui::ViewportBuilder,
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
    if options.undock {
        features.push(crate::undock::UNDOCK);
    }
    if options.mcp {
        features.push(crate::mcp::MCP);
    }
    if options.parts.iter().any(|part| part.role == crate::protocol::Role::Layer3d) {
        features.push(crate::protocol::LAYER3D);
    }
    let parts = options.parts.clone();
    let mut guest = match &options.device {
        Some(device) => Guest::connect_with(app, tool_sets, &features, parts, device.as_ref())?,
        None => Guest::connect_with(app, tool_sets, &features, parts, &crate::guest::default_device)?,
    };
    let own_window = match options.window.title {
        Some(_) => options.window.clone(),
        None => options.window.clone().with_title(&app.name),
    };
    let mut offscreen = OffscreenUi::with_options(&guest, own_window, options.renderer);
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

    let result = pace(&mut guest, &mut offscreen, |guest, offscreen, target, step| {
        let close = step.closing;
        crate::document::give(&offscreen.ctx, step.saves);
        crate::commands::context::give(&offscreen.ctx, step.runs);
        crate::design::give(&offscreen.ctx, step.designs);
        if let Some(enabled) = step.tool_sets {
            crate::tool_sets::give(&offscreen.ctx, enabled);
        }
        let clear = app.clear_color(&offscreen.ctx.global_style().visuals);
        let output = offscreen.frame_with(guest, target, clear, |ctx, mut input| {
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
        Ok(Pass { repaint_delay: output.repaint_delay, close: output.commands.contains(&egui::ViewportCommand::Close), window: output.window })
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
    /// What became of a pass drawn into the guest's own window.
    pub window: Option<WindowFrame>,
}

/// The host's move the guest has made but not answered yet: answered once a frame is drawn in the
/// new place.
#[derive(Clone, Copy)]
enum Move {
    Out(u64),
    In(u64),
}

/// How long to wait for a texture to come back when the host holds all of them.
const TEXTURE_WAIT: Duration = Duration::from_millis(4);
/// The longest the guest sleeps with nothing to do, so a missed wake-up cannot stall it.
const IDLE: Duration = Duration::from_millis(250);

/// The guest's frame loop, paced by the host: when something changed, the guest asks for a frame
/// (`frame.request`) and draws when the host answers (`frame.next`), once per host frame. Only the
/// first frame is drawn unasked, so the panel has something to show, and the first after docking
/// again. Undocked, the guest draws into its own window when something changed, paced by the
/// window's display; the host's messages and the window's events end the same wait.
///
/// `draw` runs a pass into `target` with what the host asked for since the last one ([`Step`]).
/// The placed parts are drawn in every pass but the closing one, also while the host hides the
/// panel ([`Target::Parts`]: a 3D layer over the host's own view). When the host closes (or is
/// gone), `draw` runs once more into [`Target::Nothing`] with `Step::closing`: the app sees the
/// close request and can keep its work; then the host's `session.close` is answered. The app
/// closing itself says `session.goodbye`.
pub(crate) fn pace(
    guest: &mut Guest,
    offscreen: &mut OffscreenUi,
    mut draw: impl FnMut(&mut Guest, &mut OffscreenUi, Target, Step) -> Result<Pass>,
) -> Result<()> {
    let mut tool_sets = None;
    let mut saves = Vec::new();
    let mut runs = Vec::new();
    let mut designs = Vec::new();
    let mut changed = true;
    // Another thread asked for a pass: it runs even when no frame can be drawn.
    let mut woken = false;
    // A frame may be drawn: the host granted one (`frame.next`), or, undocked, the window system.
    let mut may_draw = true;
    // A frame was asked of whichever grants them, since the time given.
    let mut requested: Option<Instant> = None;
    let mut closing = false;
    let mut repaint_at: Option<Instant> = None;
    // The user closed the undocked window, or it failed: the host is told, and decides.
    let mut window_closed = false;
    let mut undocked = offscreen.undocked();
    let mut moving: Option<Move> = None;
    let mut frame_rate = crate::stats::FrameRate::new("guest: frames drawn");
    // A frame can be drawn into the window, or when the panel has a free texture, or when the host
    // hides the panel and only the placed parts are drawn.
    let drawable = |guest: &Guest, undocked: bool| undocked || !guest.panel_shown() || guest.acquire().is_some();
    // The first pass comes before anything the host sent is read: it shows the app's state as it
    // starts, its catalogue among it, which the host's first requests are then checked against.
    let mut first = true;
    loop {
        // A window that failed docked the guest by itself: the host hears it as a closed window.
        if offscreen.undocked() != undocked {
            undocked = !undocked;
            window_closed |= !undocked;
            changed = true;
            may_draw = true;
            requested = None;
        }
        // The user's asks go to the host, which decides (rule 6).
        if std::mem::take(&mut window_closed) {
            guest.undock_closed()?;
        }
        if let Some(docked) = crate::undock::take_ask(&offscreen.ctx) {
            guest.undock_wanted(docked)?;
        }
        // Ask before waiting: the answer is what ends the wait.
        if changed && !may_draw && requested.is_none() {
            ask_frame(guest, offscreen, undocked)?;
            requested = Some(Instant::now());
        }
        let ready = changed && may_draw;
        // The earliest of a repaint egui asked for, the textures' trim, and a pass with no frame for
        // a window that grants none (below).
        let unshown = requested.filter(|_| undocked).map(|at| at + IDLE);
        let wake = [repaint_at, guest.trim_due(), unshown].into_iter().flatten().min();
        let timeout = match (ready, wake) {
            (true, _) if drawable(guest, undocked) => Duration::ZERO,
            // Every texture is with the host: wait for a release rather than spin.
            (true, _) => TEXTURE_WAIT,
            (false, Some(at)) => at.saturating_duration_since(Instant::now()).min(IDLE),
            (false, None) => IDLE,
        };
        // Once the guest has had a window, its event loop is what waits: the channel wakes it too.
        let host_timeout = match offscreen.pump_window(timeout) {
            Some(pumped) => {
                changed |= pumped.changed;
                window_closed |= pumped.close_requested;
                if pumped.redraw && undocked {
                    may_draw = true;
                    requested = None;
                }
                Duration::ZERO
            }
            None => timeout,
        };
        let events = if std::mem::take(&mut first) { Vec::new() } else { guest.wait(host_timeout) };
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
                    requested = None;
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
                    requested = None;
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
                GuestEvent::UndockOut { req, rect } => {
                    overtake(guest, moving.take())?;
                    let rect = rect.map(|[x, y, width, height]| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height)));
                    match offscreen.undock(guest, rect) {
                        Ok(()) => {
                            log::info!("undocked: drawing into a window of its own on the same device ({})", guest.adapter.get_info().name);
                            moving = Some(Move::Out(req));
                        }
                        Err(e) => guest.undock_answer(req, Err(Failure::refused(codes::UNDOCK_REFUSED, e.to_string())))?,
                    }
                    // The first frame in the new place is drawn unasked.
                    undocked = offscreen.undocked();
                    changed = true;
                    may_draw = true;
                    requested = None;
                }
                GuestEvent::UndockIn { req } => {
                    overtake(guest, moving.take())?;
                    offscreen.dock();
                    log::info!("docked: drawing into the host's panel again");
                    moving = Some(Move::In(req));
                    undocked = false;
                    changed = true;
                    may_draw = true;
                    requested = None;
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
            draw(guest, offscreen, Target::Nothing, step)?;
            guest.closed();
            return Ok(());
        }
        // A save, a command or another thread's work is due even while the panel is hidden, when no
        // `frame.next` comes: a pass that draws nothing hands it to the app. (A save that needs a
        // file chosen in the panel waits until the panel shows.) A window the window system does
        // not show grants no frame either: the app's own passes (a job's answer) run without one,
        // at most every IDLE.
        let woke = std::mem::take(&mut woken);
        let window_unshown = undocked && changed && requested.is_some_and(|at| at.elapsed() >= IDLE);
        let due = woke || !saves.is_empty() || !runs.is_empty() || !designs.is_empty() || window_unshown;
        if due && !(changed && may_draw && drawable(guest, undocked)) {
            if window_unshown {
                requested = Some(Instant::now());
            }
            let step = Step {
                closing: false,
                tool_sets: tool_sets.take(),
                saves: std::mem::take(&mut saves),
                runs: std::mem::take(&mut runs),
                designs: std::mem::take(&mut designs),
            };
            let pass = draw(guest, offscreen, Target::Nothing, step)?;
            // Undocked, the app's own Close takes it back into the host, not away.
            if pass.close && undocked {
                window_closed = true;
            } else if pass.close {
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
        if changed && !may_draw && requested.is_none() {
            ask_frame(guest, offscreen, undocked)?;
            requested = Some(Instant::now());
        }
        if !(changed && may_draw) {
            continue;
        }
        // A hidden panel is not drawn: only the placed parts are. Undocked, the pass draws into the
        // window and needs no texture.
        let target = match (undocked, guest.panel_shown(), guest.acquire()) {
            (true, _, _) => Target::Window,
            (false, false, _) => Target::Parts,
            (false, true, Some(index)) => Target::Panel(index),
            (false, true, None) => continue,
        };

        let started = Instant::now();
        let step = Step {
            closing: false,
            tool_sets: tool_sets.take(),
            saves: std::mem::take(&mut saves),
            runs: std::mem::take(&mut runs),
            designs: std::mem::take(&mut designs),
        };
        let pass = draw(guest, offscreen, target, step)?;
        moving = match (moving, &pass.window) {
            // In its own window once a frame shows there; a window that failed refuses the move, and
            // the guest is back in the host's surfaces as the host thinks it is.
            (Some(Move::Out(req)), Some(WindowFrame::Presented)) => guest.undock_answer(req, Ok(())).map(|()| None)?,
            (Some(Move::Out(req)), Some(WindowFrame::Failed(reason))) => {
                undocked = false;
                guest.undock_answer(req, Err(Failure::refused(codes::UNDOCK_REFUSED, reason.clone()))).map(|()| None)?
            }
            // Back once a frame is drawn for the host's surfaces.
            (Some(Move::In(req)), None) => guest.undock_answer(req, Ok(())).map(|()| None)?,
            (still, _) => still,
        };
        frame_rate.frame(&[("frame", started.elapsed()), ("on the GPU, from submission", guest.last_gpu_time())]);
        // Undocked, the app's own Close takes it back into the host, not away.
        if pass.close && undocked {
            window_closed = true;
        } else if pass.close {
            guest.goodbye(Reason::Closed);
            return Ok(());
        }
        may_draw = false;
        // egui asks for its next pass now (an animation) or after a delay (a blinking cursor, a
        // tooltip); either way the frame is asked of the host (or the window system) when it is due.
        changed = pass.repaint_delay.is_zero();
        repaint_at = (!changed && pass.repaint_delay < Duration::from_secs(3600)).then(|| started + pass.repaint_delay);
    }
}

/// Answer a move the host overtook with a newer one before it was done: one back in was done, one
/// out had not shown yet.
fn overtake(guest: &mut Guest, moving: Option<Move>) -> Result<()> {
    match moving {
        Some(Move::In(req)) => guest.undock_answer(req, Ok(())),
        Some(Move::Out(req)) => guest.undock_answer(req, Err(Failure::refused(codes::UNDOCK_REFUSED, "taken back before its window showed"))),
        None => Ok(()),
    }
}

/// Ask for the next frame of whoever grants them: the host (`frame.request`), or, undocked, the
/// window system.
fn ask_frame(guest: &mut Guest, offscreen: &OffscreenUi, undocked: bool) -> Result<()> {
    if undocked {
        offscreen.request_window_frame();
        Ok(())
    } else {
        guest.request_frame()
    }
}
