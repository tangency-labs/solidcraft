//! A window runner of our own: winit's event loop, egui-winit's input and [`Painter`], with no
//! eframe. SolidCraft runs on it only when asked to.
//!
//! The loop does what eframe's wgpu integration does: input goes to each window's egui-winit
//! state, `RedrawRequested` runs that window's pass and paints it, egui's repaint requests (also
//! from other threads) wake the loop through its proxy, and the viewport commands of each pass
//! are applied to its window. A hidden or minimized window gets no `RedrawRequested` on Windows,
//! so the loop paints it itself when its repaint is due, at most every 100 ms. Every egui viewport
//! gets a native window:
//! - the main window (`ViewportId::ROOT`) runs [`App::ui`];
//! - a deferred viewport (`Context::show_viewport_deferred`) runs its own callback in its own pass;
//! - an immediate viewport (`Context::show_viewport_immediate`) runs inside its parent's pass and
//!   is painted there.
//!
//! Windows are created only where winit hands out its `ActiveEventLoop` (never from inside a
//! pass, which would need eframe's raw-pointer thread-local): a viewport first seen during a pass
//! gets its window when the loop next waits, and an immediate viewport without a window yet runs
//! its callback in a pass of its own that paints nothing, as egui requires the callback to run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use egui::{
    DeferredViewportUiCallback, ImmediateViewport, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, ViewportIdMap, ViewportIdPair,
    ViewportIdSet, ViewportInfo, ViewportOutput,
};
use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::painter::Painter;
use crate::recovery::{DeviceReset, Request};
use egui_wgpu::{RenderState, WgpuConfiguration};

/// How soon the loop paints a window that the window system will not ask to repaint. eframe uses
/// the same interval for invisible windows: long enough not to busy-loop, short enough that a
/// viewport command such as `Visible(true)` is applied promptly.
const HIDDEN_WINDOW_REPAINT_INTERVAL: Duration = Duration::from_millis(100);

/// What runs in the main window.
pub trait App {
    /// The app's logic, before each pass's UI, and alone when the loop is asked for it
    /// ([`Waker::run_logic`]) without painting.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &Frame<'_>) {}

    /// One pass of the main window's UI. `frame` has the window's graphics state once the device
    /// is up. Pop-out windows are egui viewports shown from here.
    fn ui(&mut self, ui: &mut egui::Ui, frame: &Frame<'_>);

    /// Change the main window's input before its pass sees it. Not called for a logic pass alone
    /// ([`Waker::run_logic`]), which reads no events.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, _raw: &mut egui::RawInput) {}

    /// Whether a main-window event asks for a pass; `None` keeps egui-winit's answer.
    fn repaint_on_window_event(&mut self, _event: &WindowEvent) -> Option<bool> {
        None
    }

    /// Whether a device event (raw mouse motion) asks for a pass; `None` keeps egui-winit's answer.
    fn repaint_on_device_event(&mut self, _event: &winit::event::DeviceEvent) -> Option<bool> {
        None
    }

    /// Save what the app keeps across runs: every [`App::auto_save_interval`] and before exit.
    fn save(&mut self) {}

    /// The main window's size and place, given just before each [`App::save`] for the app to keep
    /// (and hand back as [`RunOptions::window_settings`] next run).
    fn window_settings(&mut self, _settings: egui_winit::WindowSettings) {}

    /// How often [`App::save`] runs while the app runs.
    fn auto_save_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(30)
    }

    /// The colour the main window is cleared to before egui draws.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    /// Called once when the main window closes for good, while it is still shown. A program that
    /// has to come to the front after this one starts here: Windows only lets it while this app
    /// is in front.
    fn closing(&mut self) {}

    /// Called once when the main window closes, before the loop ends. The windows are hidden.
    fn on_exit(&mut self) {}

    /// The device was lost and, as asked ([`Created::reset`]), a new one was made for the same
    /// windows: `render_state` is it, for the app to build its own GPU resources on again (egui's
    /// textures are back already). `None`: no new device could be made; the windows can't draw.
    fn device_recreated(&mut self, _ctx: &egui::Context, _render_state: Option<&RenderState>) {}
}

/// The window's state an [`App`] pass can see.
pub struct Frame<'a> {
    render_state: Option<&'a RenderState>,
}

impl Frame<'_> {
    /// The device, queue and egui renderer the windows draw with.
    pub fn render_state(&self) -> Option<&RenderState> {
        self.render_state
    }
}

/// What the app is made with, once the main window and its device are up.
pub struct Created {
    pub ctx: egui::Context,
    pub render_state: Option<RenderState>,
    /// Wakes the loop from other threads.
    pub waker: Waker,
    /// The main window, for what needs its native handle (its monitor's work area, an X11
    /// activation request).
    pub window: Option<Arc<Window>>,
    /// Asks for a new device once this one is lost ([`crate::recovery`]); the runner makes it
    /// between frames and calls [`App::device_recreated`].
    pub reset: DeviceReset,
}

/// Wakes the loop from any thread.
#[derive(Clone)]
pub struct Waker(EventLoopProxy<UserEvent>);

impl Waker {
    /// Run the app's logic once now, without painting (a control request on a window the
    /// compositor gives no frames, #743).
    pub fn run_logic(&self) {
        // The loop is gone once the main window has closed: nothing to wake.
        let _ = self.0.send_event(UserEvent::RunLogicNow);
    }
}

/// How the main window is opened and drawn.
pub struct RunOptions {
    pub viewport: ViewportBuilder,
    /// Changes winit's event loop before it is built (X11 instead of Wayland, for one).
    pub event_loop_builder: Option<Box<dyn FnOnce(&mut winit::event_loop::EventLoopBuilder<UserEvent>)>>,
    /// The device and surfaces, as eframe takes them (`NativeOptions::wgpu_options`).
    pub wgpu: WgpuConfiguration,
    pub renderer: egui_wgpu::RendererOptions,
    pub transparent: bool,
    /// The main window's size and place from the last run, restored when it opens (clamped to
    /// the monitors there are now), as eframe's `persist_window` does.
    pub window_settings: Option<egui_winit::WindowSettings>,
    /// The scale of the monitor `window_settings` were saved on, which they hold but don't give
    /// out. With it, a window that still fits where it was is left there (#19251).
    pub saved_scale: Option<f32>,
    /// Optional platform surface host (e.g. Windows OpenGL borderless child `HWND`).
    pub surface_host: Option<Arc<dyn crate::SurfaceHost>>,
    /// egui's memory from the last run, in the context before the main window opens: its zoom
    /// (the app's interface scale) turns `window_settings`' points into the window's size, as
    /// it turned the window's size into them when they were saved (#33467).
    pub memory: Option<egui::Memory>,
}

/// An error running the window.
#[derive(thiserror::Error, Debug)]
pub enum RunError {
    #[error(transparent)]
    EventLoop(#[from] winit::error::EventLoopError),
    #[error(transparent)]
    Os(#[from] winit::error::OsError),
    #[error(transparent)]
    Gpu(#[from] crate::painter::OpenError),
}

/// What the loop is woken with from other threads.
#[derive(Debug)]
pub enum UserEvent {
    /// egui asked `viewport` to repaint at `when`, during the pass numbered `cumulative_pass_nr`.
    Repaint { viewport: ViewportId, when: Instant, cumulative_pass_nr: u64 },
    /// [`Waker::run_logic`].
    RunLogicNow,
    /// A screen reader's request or state change (AccessKit).
    AccessKit(egui_winit::accesskit_winit::Event),
}

impl From<egui_winit::accesskit_winit::Event> for UserEvent {
    fn from(event: egui_winit::accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

/// Opens the main window, makes the app with `create` once the window and its device are up, and
/// runs it until the main window closes.
///
/// # Errors
/// The event loop, the main window or the graphics device could not be created.
pub fn run<'a>(mut options: RunOptions, create: impl FnOnce(Created) -> Box<dyn App + 'a> + 'a) -> Result<(), RunError> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    if let Some(change) = options.event_loop_builder.take() {
        change(&mut builder);
    }
    let event_loop = builder.build()?;
    // OpenGL makes its surfaces on the display the instance was made for, so the instance gets the
    // window system's display, as eframe gives it. Without it GL finds no display to match the
    // window and the start fails or hangs (X11, Wayland).
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu.wgpu_setup
        && setup.display_handle.is_none()
    {
        setup.display_handle = Some(Box::new(event_loop.owned_display_handle()));
    }
    let ctx = new_context(options.memory.take());
    let proxy = event_loop.create_proxy();
    let waker = Waker(proxy.clone());
    let accesskit_proxy = proxy.clone();
    ctx.set_request_repaint_callback(move |info| {
        let when = Instant::now() + info.delay;
        let cumulative_pass_nr = info.current_cumulative_pass_nr;
        // The loop is gone once the main window has closed: nothing to wake.
        let _ = proxy.send_event(UserEvent::Repaint { viewport: info.viewport_id, when, cumulative_pass_nr });
    });
    let painter =
        pollster::block_on(Painter::new(ctx.clone(), options.wgpu, options.transparent, options.renderer)).with_surface_host(options.surface_host);
    let mut viewports = ViewportIdMap::default();
    viewports.insert(ViewportId::ROOT, Viewport::new(ViewportIdPair::ROOT, ViewportClass::Root, options.viewport, None));
    let shared = Rc::new(RefCell::new(Shared {
        ctx: ctx.clone(),
        began: Instant::now(),
        painter,
        viewports,
        waiting_textures: WaitingTextures::default(),
        by_window: HashMap::new(),
        restore: options.window_settings,
        saved_scale: options.saved_scale,
        normal_geometry: None,
        shown_settings: None,
        proxy: accesskit_proxy,
    }));
    egui::Context::set_immediate_viewport_renderer({
        let shared = Rc::downgrade(&shared);
        move |ctx, immediate| match shared.upgrade() {
            Some(shared) => render_immediate(&shared, immediate),
            // The loop has ended; egui still needs the callback run.
            None => run_without_window(ctx, immediate),
        }
    });
    // The painter's, so that the app hears from it as well (`DeviceReset::take_unusable`).
    let reset = shared.borrow().painter.reset.clone();
    let mut runner = Runner { shared, app: None, create: Some(Box::new(create)), waker, saved_at: Instant::now(), error: None, reset };
    event_loop.run_app(&mut runner)?;
    match runner.error.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// One native window and its egui viewport.
struct Viewport {
    ids: ViewportIdPair,
    class: ViewportClass,
    builder: ViewportBuilder,
    /// Commands from a pass before the window existed, applied once it does.
    deferred_commands: Vec<ViewportCommand>,
    info: ViewportInfo,
    actions: Vec<egui_winit::ActionRequested>,
    /// A deferred viewport's UI (`None` for the main window and immediate viewports).
    ui_cb: Option<Arc<DeferredViewportUiCallback>>,
    window: Option<Arc<Window>>,
    state: Option<egui_winit::State>,
    /// When the window asked to be painted next, if it did.
    repaint_at: Option<Instant>,
    /// The window opens hidden and is shown after its first frame is painted, as eframe does, so
    /// it never shows blank, and AccessKit can attach to it before it shows.
    show_after_paint: bool,
    /// The pointer its last UI pass asked for, kept through logic passes.
    pointer: Pointer,
}

/// The texture changes of every window's passes, in order, until the next window paints them.
///
/// All windows draw from the same textures, letters among them, and egui sends each change only
/// once, with whichever window's pass ends next: a second window's pass, run inside the main
/// window's, takes along the letters the main window has laid out so far. Kept with the second
/// window until its own paint, they came too late for the main window, which drew blanks (#28325).
#[derive(Default)]
struct WaitingTextures(egui::TexturesDelta);

impl WaitingTextures {
    fn add(&mut self, changes: egui::TexturesDelta) {
        self.0.append(changes);
    }
}

impl Drop for WaitingTextures {
    /// The app is quitting: texture changes still waiting for a paint are dropped on purpose
    /// (egui's development check stops the app over unhandled ones).
    fn drop(&mut self) {
        self.0.clear();
    }
}

/// The pointer a window's widgets asked for: an icon, or a picture of its own.
#[derive(Clone, Default)]
struct Pointer {
    icon: egui::CursorIcon,
    image: Option<egui::CustomCursorImage>,
}

impl Pointer {
    fn of(output: &egui::PlatformOutput) -> Self {
        Self { icon: output.cursor_icon, image: output.cursor_image.clone() }
    }
}

/// A logic pass's output for a window whose last UI pass asked for `pointer`. A logic pass draws
/// no widgets, so its output asks for the arrow. Applied as it is, every control request (each
/// connected MCP server sends one twice a second, and an agent at work many more) turned the
/// pointer over a text box or a button into the arrow until the next frame, so it flickered. The
/// window keeps the pointer of its last UI pass; the logic pass's commands (copying, opening a
/// link) still go through. The input method is kept by the app's own logic (#24656).
fn keep_pointer(mut output: egui::PlatformOutput, pointer: &Pointer) -> egui::PlatformOutput {
    output.cursor_icon = pointer.icon;
    output.cursor_image = pointer.image.clone();
    output
}

impl Viewport {
    fn new(ids: ViewportIdPair, class: ViewportClass, builder: ViewportBuilder, ui_cb: Option<Arc<DeferredViewportUiCallback>>) -> Self {
        Self {
            ids,
            class,
            builder,
            deferred_commands: Vec::new(),
            info: ViewportInfo::default(),
            actions: Vec::new(),
            ui_cb,
            window: None,
            state: None,
            repaint_at: Some(Instant::now()),
            show_after_paint: false,
            pointer: Pointer::default(),
        }
    }

    fn ask_repaint(&mut self, when: Instant) {
        self.repaint_at = Some(self.repaint_at.map_or(when, |at| at.min(when)));
    }

    /// Asks for a repaint, but no sooner than [`HIDDEN_WINDOW_REPAINT_INTERVAL`] for a window that
    /// the window system will not ask to paint: else a pass's own request would paint it in a loop.
    fn ask_repaint_throttled(&mut self, when: Instant) {
        self.ask_repaint(throttled_repaint_at(Instant::now(), when, self.paints_itself()));
    }

    /// Whether the loop paints this viewport itself: a hidden or minimized window gets no
    /// `RedrawRequested` on Windows.
    fn paints_itself(&self) -> bool {
        self.window.as_ref().is_some_and(|window| paints_without_redraw_request(window.is_visible(), window.is_minimized()))
    }
}

/// Which of the `pending` viewports opens its window next: the first whose owner's window
/// (`owner_of`) isn't itself still to be opened, since a window is made with a live owner; the
/// first one when each waits for another. `pending` is not empty.
fn next_to_open(pending: &[ViewportId], owner_of: impl Fn(ViewportId) -> Option<ViewportId>) -> usize {
    pending.iter().position(|id| owner_of(*id).is_none_or(|owner| !pending.contains(&owner))).unwrap_or(0)
}

/// What the loop and the immediate viewport renderer share.
struct Shared {
    ctx: egui::Context,
    /// When the run began: the one clock of every window ([`on_clock`]).
    began: Instant,
    painter: Painter,
    viewports: ViewportIdMap<Viewport>,
    waiting_textures: WaitingTextures,
    by_window: HashMap<WindowId, ViewportId>,
    /// The main window's settings to restore when it opens.
    restore: Option<egui_winit::WindowSettings>,
    /// [`RunOptions::saved_scale`].
    saved_scale: Option<f32>,
    /// The main window's last size and place while neither maximized nor fullscreen.
    normal_geometry: Option<egui_winit::WindowGeometry>,
    /// The restored settings of the main window until it first shows (macOS enters fullscreen
    /// only then).
    shown_settings: Option<egui_winit::WindowSettings>,
    /// For AccessKit (screen readers) to wake the loop.
    proxy: EventLoopProxy<UserEvent>,
}

impl Shared {
    /// Opens the windows of viewports that have none yet (the main one first).
    fn open_pending(&mut self, event_loop: &ActiveEventLoop) -> Result<(), RunError> {
        let mut pending: Vec<ViewportId> = self.viewports.iter().filter(|(_, v)| v.window.is_none()).map(|(id, _)| *id).collect();
        pending.sort_by_key(|id| *id != ViewportId::ROOT);
        while !pending.is_empty() {
            let owner_of = |id: ViewportId| self.viewports.get(&id).and_then(|v| v.builder.native_owner).filter(|owner| *owner != id);
            let id = pending.remove(next_to_open(&pending, owner_of));
            let owner = owner_of(id).and_then(|owner| self.viewports.get(&owner)?.window.clone());
            let Some(viewport) = self.viewports.get_mut(&id) else { continue };
            let restore = if id == ViewportId::ROOT { self.restore.take() } else { None };
            if let Some(mut settings) = restore {
                let zoom = self.ctx.zoom_factor();
                settings.clamp_size_to_sane_values(largest_monitor_points(zoom, event_loop));
                let covered = self.saved_scale.and_then(|scale| saved_area(&settings, zoom, scale));
                if !(cfg!(windows) && covered.is_some_and(|area| stands_on_a_monitor(area, &monitor_areas(event_loop)))) {
                    settings.clamp_position_to_monitors(zoom, event_loop);
                }
                viewport.builder = settings.initialize_viewport_builder(zoom, viewport.builder.clone());
                self.restore = Some(settings);
            } else if id == ViewportId::ROOT
                && viewport.builder.clamp_size_to_monitor_size.unwrap_or(true)
                && let Some(size) = viewport.builder.inner_size
            {
                // A window larger than the monitor crashes on some Linux systems and doesn't
                // appear on Windows, so its first size is at most the largest monitor's, as in
                // eframe.
                let largest = largest_monitor_points(self.ctx.zoom_factor(), event_loop);
                viewport.builder = viewport.builder.clone().with_inner_size(size.min(largest));
            }
            // Hidden until its first frame is painted (`show_after_paint`) unless it asked to stay hidden.
            let shows = viewport.builder.visible.unwrap_or(true);
            let hidden = viewport.builder.clone().with_visible(false);
            let window = match egui_winit::create_window_with_owner(&self.ctx, event_loop, &hidden, owner.as_ref()) {
                Ok(window) => Arc::new(window),
                Err(error) if id == ViewportId::ROOT => return Err(error.into()),
                Err(error) => {
                    log::warn!("The window of viewport {id:?} could not be opened: {error}");
                    continue;
                }
            };
            match pollster::block_on(self.painter.set_window(id, Some(Arc::clone(&window)))) {
                Ok(()) => {}
                Err(error) if id == ViewportId::ROOT => return Err(error.into()),
                Err(error) => {
                    log::warn!("The window of viewport {id:?} has no surface: {error}");
                    continue;
                }
            }
            let mut state = egui_winit::State::new(
                self.ctx.clone(),
                id,
                event_loop,
                Some(window.scale_factor() as f32),
                event_loop.system_theme(),
                self.painter.max_texture_side(),
            );
            // Screen readers: AccessKit attaches to the window while it is still hidden.
            state.init_accesskit(event_loop, &window, self.proxy.clone());
            egui_winit::update_viewport_info(&mut viewport.info, &self.ctx, &window, true);
            let commands = std::mem::take(&mut viewport.deferred_commands);
            // A show or hide asked for before the window existed decides whether it shows after
            // its first frame; the last one counts.
            let shows = commands
                .iter()
                .rev()
                .find_map(|c| match c {
                    ViewportCommand::Visible(v) => Some(*v),
                    _ => None,
                })
                .unwrap_or(shows);
            egui_winit::process_viewport_commands(&self.ctx, &mut viewport.info, commands, &window, &mut viewport.actions);
            if id == ViewportId::ROOT
                && let Some(settings) = self.restore.take()
            {
                settings.initialize_window(&window);
                self.shown_settings = Some(settings);
            }
            viewport.show_after_paint = shows;
            self.by_window.insert(window.id(), id);
            viewport.window = Some(window);
            viewport.state = Some(state);
            viewport.ask_repaint(Instant::now());
        }
        Ok(())
    }

    /// The lost device's replacement: the painter forgets it ([`Painter::reset_device`]) and makes a
    /// new one for every open window, the main one first, with the request's configuration, else
    /// its fallback. `None` when neither gives the main window a device.
    fn remake_device(&mut self, request: Request) -> Option<RenderState> {
        let mut windows: Vec<(ViewportId, Arc<Window>)> =
            self.viewports.iter().filter_map(|(id, v)| v.window.clone().map(|window| (*id, window))).collect();
        windows.sort_by_key(|(id, _)| *id != ViewportId::ROOT);
        let Request { config, fallback } = request;
        let mut attempts = vec![config];
        if let Some(fallback) = fallback {
            attempts.push(Some(fallback));
        }
        for config in attempts {
            if !self.painter.reset_device(config) {
                log::error!("graphics: the lost device's window surfaces were not released; no new device");
                return None;
            }
            let mut made = true;
            // Pop-out windows the new device gave no surface: opened again on it (#24069).
            let mut reopen = Vec::new();
            for (id, window) in &windows {
                let set = pollster::block_on(self.painter.set_window(*id, Some(Arc::clone(window))));
                let main = *id == ViewportId::ROOT;
                // A surface the new device can't configure (the old swap chain still holds the
                // window) is no surface on it.
                match new_surface(main, set.is_ok() && self.painter.surface_ready(*id)) {
                    NewSurface::Drawn => {}
                    NewSurface::NoDevice => {
                        match set {
                            Ok(()) => log::error!("graphics: the main window's surface was refused on the new device"),
                            Err(error) => log::error!("graphics: no new device for the main window: {error}"),
                        }
                        made = false;
                        break;
                    }
                    NewSurface::Reopen => {
                        match set {
                            Ok(()) => {
                                log::warn!("graphics: the window of viewport {id:?} was refused a surface on the new device; it is opened again")
                            }
                            Err(error) => {
                                log::warn!("graphics: the window of viewport {id:?} has no surface on the new device: {error}; it is opened again");
                            }
                        }
                        reopen.push(*id);
                    }
                }
            }
            if made && let Some(render_state) = self.painter.render_state() {
                self.reopen_windows(&reopen);
                let side = self.painter.max_texture_side();
                for viewport in self.viewports.values_mut() {
                    if let (Some(state), Some(side)) = (viewport.state.as_mut(), side) {
                        state.set_max_texture_side(side);
                    }
                    viewport.ask_repaint(Instant::now());
                }
                return Some(render_state);
            }
        }
        None
    }

    /// Close the windows of the `ids` viewports and forget their surfaces, so the loop's next
    /// [`Self::open_pending`] opens them again on the current device. Only their surfaces go:
    /// `Painter::set_window` with no window would forget every window's.
    fn reopen_windows(&mut self, ids: &[ViewportId]) {
        if ids.is_empty() {
            return;
        }
        for id in ids {
            let Some(viewport) = self.viewports.get_mut(id) else { continue };
            if let Some(window) = viewport.window.take() {
                self.by_window.remove(&window.id());
            }
            viewport.state = None;
        }
        let kept: ViewportIdSet = self.viewports.keys().copied().filter(|id| !ids.contains(id)).collect();
        self.painter.gc_viewports(&kept);
    }

    /// The input of `id`'s next pass, with every viewport's info, if it has a window.
    fn take_input(&mut self, id: ViewportId) -> Option<(egui::RawInput, Arc<Window>)> {
        let infos: ViewportIdMap<ViewportInfo> = self.viewports.iter().map(|(id, v)| (*id, v.info.clone())).collect();
        let viewport = self.viewports.get_mut(&id)?;
        let window = viewport.window.clone()?;
        egui_winit::update_viewport_info(&mut viewport.info, &self.ctx, &window, false);
        let state = viewport.state.as_mut()?;
        let mut input = on_clock(state.take_egui_input(&window), self.began);
        input.viewports = infos;
        if let Some(info) = input.viewports.get_mut(&id) {
            *info = viewport.info.clone();
        }
        Some((input, window))
    }

    /// Paints `id`'s pass output and applies what it asked of the windows.
    fn finish(&mut self, id: ViewportId, output: egui::FullOutput, clear: [f32; 4], event_loop: Option<&ActiveEventLoop>) {
        let egui::FullOutput { platform_output, textures_delta, shapes, pixels_per_point, viewport_output } = output;
        self.waiting_textures.add(textures_delta);
        if let Some(viewport) = self.viewports.get_mut(&id) {
            viewport.info.events.clear();
            viewport.pointer = Pointer::of(&platform_output);
            if let (Some(window), Some(state)) = (viewport.window.clone(), viewport.state.as_mut()) {
                match event_loop {
                    Some(event_loop) => state.handle_platform_output_with_event_loop(&window, event_loop, platform_output),
                    None => state.handle_platform_output(&window, platform_output),
                }
                let clipped = self.ctx.tessellate(shapes, pixels_per_point);
                let mut screenshots = Vec::new();
                viewport.actions.retain(|action| match action {
                    egui_winit::ActionRequested::Screenshot(callback) => {
                        screenshots.push(callback.clone());
                        false
                    }
                    _ => true,
                });
                self.painter.paint_and_update_textures(id, pixels_per_point, clear, &clipped, &mut self.waiting_textures.0, screenshots, &window);
                if std::mem::take(&mut viewport.show_after_paint) {
                    let settings = if id == ViewportId::ROOT { self.shown_settings.take() } else { None };
                    if let Some(settings) = &settings {
                        settings.before_first_show(&window);
                    }
                    window.set_visible(true);
                    if let Some(settings) = &settings {
                        settings.after_first_show(&window);
                    }
                }
                for action in viewport.actions.drain(..) {
                    let event = match action {
                        egui_winit::ActionRequested::Cut => Some(egui::Event::Cut),
                        egui_winit::ActionRequested::Copy => Some(egui::Event::Copy),
                        egui_winit::ActionRequested::Paste => state.clipboard_text().map(|text| egui::Event::Paste(text.replace("\r\n", "\n"))),
                        _ => None,
                    };
                    state.egui_input_mut().events.extend(event);
                }
            }
        }
        self.apply_viewport_output(viewport_output);
    }

    /// Adds viewports a pass showed, applies their commands and drops the ones it no longer shows.
    fn apply_viewport_output(&mut self, outputs: egui::OrderedViewportIdMap<ViewportOutput>) {
        let shown: ViewportIdSet = outputs.keys().copied().collect();
        let ctx = self.ctx.clone();
        for (id, output) in outputs {
            let ViewportOutput { parent, class, builder, viewport_ui_cb, commands, repaint_delay } = output;
            let ids = ViewportIdPair::from_self_and_parent(id, parent);
            let class = shown_class(id, class, viewport_ui_cb.is_some());
            let viewport = self.viewport_for(ids, class, builder, viewport_ui_cb);
            let now = commands_now(viewport.window.is_some(), commands, &mut viewport.deferred_commands);
            if let Some(window) = &viewport.window {
                egui_winit::process_viewport_commands(&ctx, &mut viewport.info, now, window, &mut viewport.actions);
            }
            if repaint_delay < std::time::Duration::MAX {
                viewport.ask_repaint_throttled(Instant::now() + repaint_delay);
            }
        }
        // A pass only lists the viewports it showed; the main window always stays.
        let gone: Vec<ViewportId> = self.viewports.keys().copied().filter(|id| *id != ViewportId::ROOT && !shown.contains(id)).collect();
        for id in gone {
            let Some(mut closed) = self.viewports.remove(&id) else { continue };
            if let Some(window) = closed.window.take() {
                self.by_window.remove(&window.id());
            }
        }
        let alive: ViewportIdSet = self.viewports.keys().copied().collect();
        self.painter.gc_viewports(&alive);
    }

    /// The viewport `ids.this`, added or updated with what its pass gave; a builder change that
    /// needs a new window drops the old one, so the loop opens it again.
    fn viewport_for(
        &mut self,
        ids: ViewportIdPair,
        class: ViewportClass,
        mut builder: ViewportBuilder,
        ui_cb: Option<Arc<DeferredViewportUiCallback>>,
    ) -> &mut Viewport {
        if builder.icon.is_none() {
            builder.icon = self.viewports.get(&ids.parent).and_then(|parent| parent.builder.icon.clone());
        }
        match self.viewports.entry(ids.this) {
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(Viewport::new(ids, class, builder, ui_cb)),
            std::collections::hash_map::Entry::Occupied(entry) => {
                let viewport = entry.into_mut();
                viewport.class = class;
                viewport.ids.parent = ids.parent;
                viewport.ui_cb = ui_cb;
                let (commands, recreate) = viewport.builder.patch(builder);
                if recreate {
                    if let Some(window) = viewport.window.take() {
                        self.by_window.remove(&window.id());
                    }
                    viewport.state = None;
                    if let Err(error) = pollster::block_on(self.painter.set_window(ids.this, None)) {
                        log::warn!("The window of viewport {:?} could not be let go: {error}", ids.this);
                    }
                }
                let now = commands_now(viewport.window.is_some(), commands, &mut viewport.deferred_commands);
                if let Some(window) = &viewport.window {
                    egui_winit::process_viewport_commands(&self.ctx, &mut viewport.info, now, window, &mut viewport.actions);
                }
                viewport
            }
        }
    }
}

/// The largest monitor's size in points (16000 a side if there is none), as eframe clamps a
/// restored window to.
fn largest_monitor_points(zoom: f32, event_loop: &ActiveEventLoop) -> egui::Vec2 {
    let largest = event_loop.available_monitors().fold(egui::Vec2::ZERO, |largest, monitor| {
        let size = monitor.size().to_logical::<f32>(f64::from(zoom) * monitor.scale_factor());
        largest.max(egui::vec2(size.width, size.height))
    });
    if largest == egui::Vec2::ZERO { egui::Vec2::splat(16000.0) } else { largest }
}

/// The pixels the main window covered when its settings were saved, on a monitor of scale
/// `scale`. `None` without a saved place or with numbers that make no sense.
fn saved_area(settings: &egui_winit::WindowSettings, zoom: f32, scale: f32) -> Option<egui::Rect> {
    // The settings give their place out only through a builder, in points.
    let place = settings.initialize_viewport_builder(zoom, ViewportBuilder::default()).position?;
    let pixels = zoom * scale;
    let area = egui::Rect::from_min_size((place.to_vec2() * pixels).to_pos2(), settings.inner_size_points() * pixels);
    (area.is_finite() && area.is_positive()).then_some(area)
}

/// The monitors' areas in pixels.
fn monitor_areas(event_loop: &ActiveEventLoop) -> Vec<egui::Rect> {
    let area = |monitor: winit::monitor::MonitorHandle| {
        let (place, size) = (monitor.position(), monitor.size());
        egui::Rect::from_min_size(egui::pos2(place.x as f32, place.y as f32), egui::vec2(size.width as f32, size.height as f32))
    };
    event_loop.available_monitors().map(area).collect()
}

/// Whether a window that covered `window` stands on one of `monitors`, with the middle of its title
/// bar there too: it can open there again. Otherwise egui-winit's clamp chooses a monitor and moves
/// the window into it. The clamp measures the window anew with each monitor's own scale, so beside
/// a small monitor a large one of a higher scale wins although the window never touched it (#19251).
fn stands_on_a_monitor(window: egui::Rect, monitors: &[egui::Rect]) -> bool {
    monitors.iter().any(|monitor| monitor.contains(window.center()) && monitor.contains(window.center_top()))
}

/// An immediate viewport's pass, run inside its parent's: with its window, painted there;
/// without one yet, run once with no input and painted nothing, and its window opened when the
/// loop next waits.
fn render_immediate(shared: &Rc<RefCell<Shared>>, immediate: ImmediateViewport<'_>) {
    let ImmediateViewport { ids, builder, mut viewport_ui_cb } = immediate;
    let (ctx, input, side) = {
        let Ok(mut shared) = shared.try_borrow_mut() else {
            log::warn!("An immediate viewport was shown while the windows were busy; it runs without a window this pass");
            return run_without_window(&egui::Context::default(), ImmediateViewport { ids, builder, viewport_ui_cb });
        };
        shared.viewport_for(ids, ViewportClass::Immediate, builder, None);
        (shared.ctx.clone(), shared.take_input(ids.this), shared.painter.max_texture_side())
    };
    let Some((input, _window)) = input else {
        // Nothing to paint into yet: only the output's texture changes are kept, for the next
        // window that paints.
        let output = ctx.run_ui(at_running_pass(&ctx, with_texture_side(windowless_input(ids.this), side)), |ui| viewport_ui_cb(ui));
        match shared.try_borrow_mut() {
            Ok(mut shared) => set_aside(output, Some(&mut shared.waiting_textures)),
            Err(_) => set_aside(output, None),
        }
        return;
    };
    let output = ctx.run_ui(at_running_pass(&ctx, input), |ui| viewport_ui_cb(ui));
    match shared.try_borrow_mut() {
        Ok(mut shared) => shared.finish(ids.this, output, [0.0; 4], None),
        Err(_) => log::warn!("An immediate viewport's frame was dropped: the windows were busy"),
    }
}

/// Runs an immediate viewport's callback in a pass that paints nothing.
fn run_without_window(ctx: &egui::Context, immediate: ImmediateViewport<'_>) {
    let ImmediateViewport { ids, mut viewport_ui_cb, .. } = immediate;
    set_aside(ctx.run_ui(windowless_input(ids.this), |ui| viewport_ui_cb(ui)), None);
}

/// The output of a pass that paints nothing: its texture changes go to `waiting`, for the next
/// window that paints, else are dropped on purpose (dropping them unhandled
/// is a bug egui checks for).
fn set_aside(mut output: egui::FullOutput, waiting: Option<&mut WaitingTextures>) {
    match waiting {
        Some(waiting) => waiting.add(std::mem::take(&mut output.textures_delta)),
        None => output.textures_delta.clear(),
    }
}

/// The class of viewport `id` as a pass's output lists it, with `callback` when it has a
/// deferred one. egui keeps a viewport's class `Deferred` once it was shown deferred, also after
/// it is shown immediate (as a pop-out view window is, once its window exists), so a viewport
/// other than the main one without a callback is immediate: its parent's pass draws it. Painted
/// on its own it would run the app's whole UI, which shows it again inside its own pass (#24651).
fn shown_class(id: ViewportId, class: ViewportClass, callback: bool) -> ViewportClass {
    if id != ViewportId::ROOT && !callback { ViewportClass::Immediate } else { class }
}

/// `input` on the clock all windows share. `egui_winit` keeps a clock for each window, and a newer
/// window's runs behind by the time it took to open. The windows share one egui context and its
/// animations, so its passes went back in time, and an animation both windows show ran the wrong
/// way.
fn on_clock(mut input: egui::RawInput, began: Instant) -> egui::RawInput {
    input.time = Some(began.elapsed().as_secs_f64());
    input
}

/// `input` at the time of the pass `ctx` is running, for an immediate viewport's pass inside it.
/// egui may lay the parent out again after it (`Context::request_discard`), at the parent's time:
/// had the inner pass read the clock itself, that would go back in time.
fn at_running_pass(ctx: &egui::Context, mut input: egui::RawInput) -> egui::RawInput {
    input.time = Some(ctx.input(|i| i.time));
    input
}

/// The input of a pass for viewport `id`, which has no window yet: no events, and default info
/// for `id` itself. egui's pass reads the current viewport's info from the input and panics
/// without it (#24651).
fn windowless_input(id: ViewportId) -> egui::RawInput {
    let mut raw = egui::RawInput { viewport_id: id, ..Default::default() };
    raw.viewports.insert(id, ViewportInfo::default());
    raw
}

/// `input` with the largest texture side the graphics device takes, as `egui_winit` gives it for
/// a pass with a window. Without it egui takes 2048 for the viewport, and since all windows share
/// one texture of letters, it threw away the main window's letters in the middle of its frame to
/// start over with a narrower one (#28325).
fn with_texture_side(mut input: egui::RawInput, side: Option<usize>) -> egui::RawInput {
    input.max_texture_side = side;
    input
}

/// The app's logic alone, for the main window with `viewports`' info. egui's logic pass reads no
/// events, so the app's input hook does not run: what it would add (the control channel's queued
/// clicks and keys) waits for the next painted pass instead of being dropped here (#25780).
fn logic_pass(
    app: &mut (dyn App + '_),
    ctx: &egui::Context,
    render_state: Option<&RenderState>,
    viewports: ViewportIdMap<ViewportInfo>,
) -> egui::LogicOutput {
    let raw = egui::RawInput { viewport_id: ViewportId::ROOT, viewports, ..Default::default() };
    ctx.run_logic(&raw, |ctx| app.logic(ctx, &Frame { render_state }))
}

struct Runner<'a> {
    shared: Rc<RefCell<Shared>>,
    /// Made once the main window is up.
    app: Option<Box<dyn App + 'a>>,
    create: Option<Box<dyn FnOnce(Created) -> Box<dyn App + 'a> + 'a>>,
    waker: Waker,
    /// When the app last saved.
    saved_at: Instant,
    /// The error that ended the loop.
    error: Option<RunError>,
    /// The app's requests for a new device ([`Created::reset`]).
    reset: DeviceReset,
}

impl Runner<'_> {
    fn open_pending(&mut self, event_loop: &ActiveEventLoop) {
        let opened = self.shared.borrow_mut().open_pending(event_loop);
        if let Err(error) = opened {
            log::error!("The window could not be opened: {error}");
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        if self.app.is_none()
            && let Some(create) = self.create.take()
        {
            let (ctx, render_state, window) = {
                let shared = self.shared.borrow();
                let window = shared.viewports.get(&ViewportId::ROOT).and_then(|root| root.window.clone());
                (shared.ctx.clone(), shared.painter.render_state(), window)
            };
            self.app = Some(create(Created { ctx, render_state, waker: self.waker.clone(), window, reset: self.reset.clone() }));
        }
    }

    /// A new device, when the app asked for one ([`DeviceReset::request`]): made for the same
    /// windows, and handed to the app ([`App::device_recreated`]).
    fn recover_device(&mut self) {
        let Some(request) = self.reset.take() else { return };
        let render_state = self.shared.borrow_mut().remake_device(request);
        let ctx = self.shared.borrow().ctx.clone();
        if let Some(app) = self.app.as_mut() {
            app.device_recreated(&ctx, render_state.as_ref());
        }
        ctx.request_repaint();
    }

    /// The app's logic alone, without painting: no input is taken or hooked, so the next pass
    /// still has it. A close of the main window the app does not cancel ends the loop here, as in
    /// a painted pass: a window the compositor gives no frames (Wayland: covered, on another
    /// workspace) is closed by its logic passes alone, by a stop signal for one (#35638).
    fn run_logic(&mut self, event_loop: &ActiveEventLoop) {
        let Some(app) = self.app.as_mut() else { return };
        let (ctx, render_state, viewports) = {
            let shared = self.shared.borrow();
            let viewports: ViewportIdMap<ViewportInfo> = shared.viewports.iter().map(|(id, v)| (*id, v.info.clone())).collect();
            (shared.ctx.clone(), shared.painter.render_state(), viewports)
        };
        let close_requested = viewports.get(&ViewportId::ROOT).is_some_and(ViewportInfo::close_requested);
        let output = logic_pass(app.as_mut(), &ctx, render_state.as_ref(), viewports);
        if close_goes_ahead(close_requested, output.viewport_commands.get(&ViewportId::ROOT).map(Vec::as_slice)) {
            event_loop.exit();
        }
        let mut shared = self.shared.borrow_mut();
        if let Some(viewport) = shared.viewports.get_mut(&ViewportId::ROOT)
            && let (Some(window), Some(state)) = (viewport.window.clone(), viewport.state.as_mut())
        {
            state.handle_platform_output_with_event_loop(&window, event_loop, keep_pointer(output.platform_output, &viewport.pointer));
        }
        for (id, commands) in output.viewport_commands {
            let ctx = shared.ctx.clone();
            if let Some(viewport) = shared.viewports.get_mut(&id) {
                match &viewport.window {
                    Some(window) => egui_winit::process_viewport_commands(&ctx, &mut viewport.info, commands, window, &mut viewport.actions),
                    None => viewport.deferred_commands.extend(commands),
                }
            }
        }
    }

    /// The app saves every [`App::auto_save_interval`].
    fn maybe_save(&mut self) {
        let due = self.app.as_ref().is_some_and(|app| self.saved_at.elapsed() >= app.auto_save_interval());
        if due {
            self.save();
            self.saved_at = Instant::now();
        }
    }

    /// The main window's settings, then the app's save.
    fn save(&mut self) {
        let settings = self.capture_window_settings();
        if let Some(app) = self.app.as_mut() {
            if let Some(settings) = settings {
                app.window_settings(settings);
            }
            app.save();
        }
    }

    fn capture_window_settings(&mut self) -> Option<egui_winit::WindowSettings> {
        let mut shared = self.shared.borrow_mut();
        let zoom = shared.ctx.zoom_factor();
        let window = shared.viewports.get(&ViewportId::ROOT).and_then(|root| root.window.clone());
        window.map(|window| {
            let settings = egui_winit::WindowSettings::from_window(zoom, &window, shared.normal_geometry);
            shared.normal_geometry = Some(settings.normal_geometry());
            settings
        })
    }

    /// Hide every open OS window as exit cleanup begins so Windows DWM does not ghost a visible
    /// window as "(Not Responding)" while settings flush, child agents stop, and GPU resources
    /// tear down (#25422).
    fn hide_windows(&self) {
        for viewport in self.shared.borrow().viewports.values() {
            if let Some(window) = &viewport.window {
                window.set_visible(false);
            }
        }
    }

    /// Runs viewport `id`'s pass and paints it. An immediate viewport is painted in its parent's.
    fn paint(&mut self, event_loop: &ActiveEventLoop, id: ViewportId) {
        // Not a pass on a device that is gone, when a new one is asked for.
        self.recover_device();
        let Some(app) = self.app.as_mut() else { return };
        let (mut input, ui_cb, render_state, ctx) = {
            let mut shared = self.shared.borrow_mut();
            let Some(viewport) = shared.viewports.get_mut(&id) else { return };
            viewport.repaint_at = None;
            if viewport.class == ViewportClass::Immediate {
                let parent = viewport.ids.parent;
                if let Some(parent) = shared.viewports.get_mut(&parent) {
                    parent.ask_repaint(Instant::now());
                }
                return;
            }
            let ui_cb = viewport.ui_cb.clone();
            let Some((input, _)) = shared.take_input(id) else { return };
            (input, ui_cb, shared.painter.render_state(), shared.ctx.clone())
        };
        // No borrow is held here: immediate viewports shown by this pass take it.
        let root = id == ViewportId::ROOT;
        if root {
            app.raw_input_hook(&ctx, &mut input);
        }
        let close_requested = root && input.viewport().close_requested();
        let output = match &ui_cb {
            Some(ui_cb) => ctx.run_ui(input, |ui| ui_cb(ui)),
            None => ctx.run_ui(input, |ui| {
                let frame = Frame { render_state: render_state.as_ref() };
                app.logic(ui.ctx(), &frame);
                app.ui(ui, &frame);
            }),
        };
        // The app answers a close with `ViewportCommand::CancelClose` in the same pass.
        let closes = close_goes_ahead(close_requested, output.viewport_output.get(&ViewportId::ROOT).map(|root| root.commands.as_slice()));
        let clear = if root { app.clear_color(&ctx.global_style().visuals) } else { [0.0; 4] };
        self.shared.borrow_mut().finish(id, output, clear, Some(event_loop));
        if closes {
            event_loop.exit();
        } else if root {
            self.maybe_save();
        }
    }
}

impl ApplicationHandler<UserEvent> for Runner<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.open_pending(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::RunLogicNow => self.run_logic(event_loop),
            UserEvent::AccessKit(event) => {
                use egui_winit::accesskit_winit::WindowEvent as Ak;
                let mut shared = self.shared.borrow_mut();
                let Some(id) = shared.by_window.get(&event.window_id).copied() else { return };
                let Some(viewport) = shared.viewports.get_mut(&id) else { return };
                let Some(state) = viewport.state.as_mut() else { return };
                match event.window_event {
                    // The first tree is sent with the next frame, at once (eframe does the same).
                    Ak::InitialTreeRequested => {
                        state.egui_ctx().enable_accesskit();
                        viewport.ask_repaint(Instant::now());
                    }
                    Ak::ActionRequested(request) => {
                        state.on_accesskit_action_request(request);
                        viewport.ask_repaint(Instant::now());
                    }
                    Ak::AccessibilityDeactivated => state.egui_ctx().disable_accesskit(),
                }
            }
            UserEvent::Repaint { viewport, when, cumulative_pass_nr } => {
                let mut shared = self.shared.borrow_mut();
                if !repaint_still_wanted(shared.ctx.cumulative_pass_nr_for(viewport), cumulative_pass_nr) {
                    return;
                }
                if let Some(v) = shared.viewports.get_mut(&viewport) {
                    v.ask_repaint_throttled(when);
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(id) = self.shared.borrow().by_window.get(&window_id).copied() else { return };
        if matches!(event, WindowEvent::RedrawRequested) {
            self.paint(event_loop, id);
            return;
        }
        let mut shared = self.shared.borrow_mut();
        let Shared { painter, viewports, .. } = &mut *shared;
        let Some(viewport) = viewports.get_mut(&id) else { return };
        match &event {
            WindowEvent::Resized(size) => {
                if let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                    painter.on_window_resized(id, width, height);
                }
            }
            WindowEvent::CloseRequested => {
                // The app may cancel the close (`ViewportCommand::CancelClose`) in its next pass.
                viewport.info.events.push(egui::ViewportEvent::Close);
                viewport.ask_repaint(Instant::now());
            }
            _ => {}
        }
        if let (Some(window), Some(state)) = (viewport.window.clone(), viewport.state.as_mut()) {
            let repaint = state.on_window_event(&window, &event).repaint;
            // The app may answer for the main window's events (pointer motion that changes nothing).
            let asked = match self.app.as_mut() {
                Some(app) if id == ViewportId::ROOT => app.repaint_on_window_event(&event).unwrap_or(repaint),
                _ => repaint,
            };
            if asked {
                viewport.ask_repaint(Instant::now());
            }
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        let winit::event::DeviceEvent::MouseMotion { delta } = event else { return };
        let mut shared = self.shared.borrow_mut();
        // Raw motion goes to the focused window, as in eframe.
        for (id, viewport) in shared.viewports.iter_mut() {
            if viewport.info.focused == Some(true)
                && let Some(state) = viewport.state.as_mut()
            {
                let repaint = state.on_mouse_motion(delta);
                let asked = match self.app.as_mut() {
                    Some(app) if *id == ViewportId::ROOT => app.repaint_on_device_event(&event).unwrap_or(repaint),
                    _ => repaint,
                };
                if asked {
                    viewport.ask_repaint(Instant::now());
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.recover_device();
        self.open_pending(event_loop);
        // Windows sends no `RedrawRequested` to a hidden window, so a window waiting for its first
        // frame is painted here (eframe paints at once on Windows too).
        if cfg!(windows) {
            let now = Instant::now();
            let due: Vec<ViewportId> = self
                .shared
                .borrow()
                .viewports
                .iter()
                .filter(|(_, v)| v.show_after_paint && v.window.is_some() && v.repaint_at.is_some_and(|at| at <= now))
                .map(|(id, _)| *id)
                .collect();
            for id in due {
                self.paint(event_loop, id);
            }
        }
        let now = Instant::now();
        let mut paint_here: Vec<ViewportId> = Vec::new();
        for (id, viewport) in self.shared.borrow().viewports.iter() {
            let Some(window) = &viewport.window else { continue };
            match due_repaint(viewport.repaint_at, now, paints_without_redraw_request(window.is_visible(), window.is_minimized())) {
                DueRepaint::PaintInLoop => paint_here.push(*id),
                DueRepaint::AskWindow => window.request_redraw(),
                DueRepaint::Wait => {}
            }
        }
        for id in paint_here {
            self.paint(event_loop, id);
            let after = Instant::now();
            let mut shared = self.shared.borrow_mut();
            let Some(viewport) = shared.viewports.get_mut(&id) else { continue };
            // The window system will not ask again, so keep the next pass at least one interval
            // away from the one that just ended; the pass may have asked for one of its own.
            if viewport.paints_itself()
                && let Some(at) = viewport.repaint_at
            {
                viewport.repaint_at = Some(at.max(after + HIDDEN_WINDOW_REPAINT_INTERVAL));
            }
        }
        // A pass sets the deadline of every viewport it showed, not only its own, so collect
        // every deadline again after the paints.
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for viewport in self.shared.borrow().viewports.values() {
            let Some(window) = &viewport.window else { continue };
            match due_repaint(viewport.repaint_at, now, paints_without_redraw_request(window.is_visible(), window.is_minimized())) {
                // A window the window system will not ask for is painted by the next pass; wake
                // for it at once.
                DueRepaint::PaintInLoop => next = Some(now),
                DueRepaint::AskWindow => window.request_redraw(),
                DueRepaint::Wait => {
                    if let Some(at) = viewport.repaint_at {
                        next = Some(next.map_or(at, |n| n.min(at)));
                    }
                }
            }
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        let settings = self.capture_window_settings();
        let mut app = self.app.take();
        close_down(app.as_deref_mut(), settings, || self.hide_windows());
        self.app = app;
        self.shared.borrow_mut().painter.destroy();
    }
}

/// The app's last calls, in order. `hide` takes its windows off the screen.
fn close_down(app: Option<&mut (dyn App + '_)>, settings: Option<egui_winit::WindowSettings>, hide: impl FnOnce()) {
    let Some(app) = app else { return hide() };
    app.closing();
    hide();
    if let Some(settings) = settings {
        app.window_settings(settings);
    }
    app.save();
    app.on_exit();
}

/// Whether a repaint asked for during pass `asked_in` still needs a pass, now that `current`
/// passes have begun. A request made before the pass that is running, or during it (the pass
/// count moves on as the pass ends, so the request arrives with `current` one ahead), still does:
/// that is how a control request served in a logic-only pass gets the frame its screenshot waits
/// for. One from an older pass was met by a later one. This is eframe's rule.
fn repaint_still_wanted(current: u64, asked_in: u64) -> bool {
    current == asked_in || asked_in.checked_add(1) == Some(current)
}

/// Whether a pass ends the app: the main window was asked to close (`close_requested`, in the
/// input the pass ran with) and the app did not answer with `ViewportCommand::CancelClose` among
/// the main window's commands of that pass (`root_commands`).
fn close_goes_ahead(close_requested: bool, root_commands: Option<&[ViewportCommand]>) -> bool {
    close_requested && !root_commands.is_some_and(|commands| commands.contains(&ViewportCommand::CancelClose))
}

/// Whether a window in these states gets no `RedrawRequested` from the window system, so the loop
/// must paint it itself. A hidden or minimized window gets no such event on Windows.
fn paints_without_redraw_request(visible: Option<bool>, minimized: Option<bool>) -> bool {
    visible == Some(false) || minimized == Some(true)
}

/// What the loop does for a window whose repaint time has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DueRepaint {
    /// Ask the window system for a `RedrawRequested`.
    AskWindow,
    /// Paint it in the loop: the window system will not ask.
    PaintInLoop,
    /// The repaint time is still ahead, or the window has none.
    Wait,
}

/// The repaint time to keep at `now`: for a window the window system will not ask to paint, no
/// sooner than one interval away, so a pass's own request cannot paint it in a loop.
fn throttled_repaint_at(now: Instant, when: Instant, paints_itself: bool) -> Instant {
    if paints_itself { when.max(now + HIDDEN_WINDOW_REPAINT_INTERVAL) } else { when }
}

/// Picks the loop's action for one window at `now`. Kept free of [`Window`] so a test can run it
/// where no window can be opened.
fn due_repaint(repaint_at: Option<Instant>, now: Instant, paints_itself: bool) -> DueRepaint {
    match repaint_at {
        Some(at) if at <= now => {
            if paints_itself {
                DueRepaint::PaintInLoop
            } else {
                DueRepaint::AskWindow
            }
        }
        _ => DueRepaint::Wait,
    }
}

/// What a window's surface on a replacement device means for the recovery.
#[derive(Debug, PartialEq, Eq)]
enum NewSurface {
    /// The window can draw on the new device.
    Drawn,
    /// The main window has no surface: the new device is no device for the app.
    NoDevice,
    /// A pop-out window has no surface: it is closed and opened again on the new device, else
    /// it could not draw until the user reopened it (#24069).
    Reopen,
}

/// What the new device's surface for a window means: `main` for the main window, `ready` when
/// its surface was made and configured.
fn new_surface(main: bool, ready: bool) -> NewSurface {
    match (main, ready) {
        (_, true) => NewSurface::Drawn,
        (true, false) => NewSurface::NoDevice,
        (false, false) => NewSurface::Reopen,
    }
}

/// The context the windows open with: egui's `memory` from the last run in it already, so the
/// main window is sized with the zoom its saved size was measured in (#33467). Without it the
/// window opened at zoom 1, and at an interface scale above 100% it came back smaller by that
/// scale on every start. A saved zoom that is not a positive number (a damaged settings file)
/// is taken as 1: winit refuses such a scale when the window is sized.
fn new_context(memory: Option<egui::Memory>) -> egui::Context {
    let ctx = egui::Context::default();
    if let Some(mut memory) = memory {
        let zoom = memory.options.zoom_factor;
        if !(zoom.is_finite() && zoom > 0.0) {
            memory.options.zoom_factor = 1.0;
        }
        ctx.memory_mut(|m| *m = memory);
    }
    ctx.set_embed_viewports(false);
    ctx
}

/// The viewport commands its window takes now: all of them when the viewport `has_window`; else
/// none, and they wait in `deferred` until its window opens. A builder change's commands go the
/// same way as a pass's: a panel moved into its own window by a command is shown by the
/// `Visible(true)` of its builder once its window exists, and kept for later it was never applied,
/// so the window stayed hidden (#32521).
fn commands_now(has_window: bool, commands: Vec<ViewportCommand>, deferred: &mut Vec<ViewportCommand>) -> Vec<ViewportCommand> {
    if has_window {
        commands
    } else {
        deferred.extend(commands);
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use web_time::Instant;

    use super::{DueRepaint, NewSurface, due_repaint, new_surface, next_to_open, paints_without_redraw_request, throttled_repaint_at};

    /// #20963: a pop-out is made with its owner's live window, so the owner's opens first, whatever
    /// order the viewports are listed in. An owner that isn't waiting for a window holds nothing up.
    #[test]
    fn an_owner_opens_before_the_windows_it_owns() {
        use egui::ViewportId;
        let [view, panel] = ["view", "panel"].map(ViewportId::from_hash_of);
        let owner_of = |id| match id {
            id if id == panel => Some(view),
            id if id == view => Some(ViewportId::ROOT),
            _ => None,
        };
        assert_eq!(next_to_open(&[panel, view, ViewportId::ROOT], owner_of), 2, "the main window first");
        assert_eq!(next_to_open(&[panel, view], owner_of), 1, "then the view it owns");
        assert_eq!(next_to_open(&[panel], owner_of), 0);
        assert_eq!(next_to_open(&[panel, view], |id| Some(if id == panel { view } else { panel })), 0, "a loop still opens");
    }

    /// #24651: a pop-out view window is shown deferred until its window exists, then immediate;
    /// egui still lists it as deferred, without a callback. It must stay immediate, drawn by the
    /// main window's pass, not painted on its own as if it were the main window.
    #[test]
    fn a_viewport_shown_immediate_after_deferred_is_immediate() {
        use egui::{ViewportClass, ViewportId};
        let pop_out = ViewportId::from_hash_of("pop-out view");
        assert!(super::shown_class(pop_out, ViewportClass::Deferred, false) == ViewportClass::Immediate, "no callback: drawn by its parent");
        assert!(super::shown_class(pop_out, ViewportClass::Deferred, true) == ViewportClass::Deferred, "a real deferred viewport stays");
        assert!(super::shown_class(pop_out, ViewportClass::Immediate, false) == ViewportClass::Immediate);
        assert!(super::shown_class(ViewportId::ROOT, ViewportClass::Root, false) == ViewportClass::Root, "the main window is the root");
    }

    /// #24651: a pop-out window's UI can run before its window exists (a control request's
    /// logic pass comes first); that pass must not panic in egui for want of its viewport's info.
    #[test]
    fn a_viewport_without_a_window_yet_runs_its_pass() {
        let id = egui::ViewportId::from_hash_of("pop-out view");
        let raw = super::windowless_input(id);
        assert_eq!(raw.viewport_id, id);
        assert!(raw.viewports.contains_key(&id), "the input holds the viewport's own info");
        let ctx = egui::Context::default();
        let mut ran = false;
        let output = ctx.run_ui(raw, |_| ran = true);
        assert!(ran, "the viewport's UI ran");
        // The first pass makes the font texture: kept for the window's first paint.
        let mut waiting = super::WaitingTextures::default();
        super::set_aside(output, Some(&mut waiting));
        assert!(!waiting.0.is_empty(), "the pass's texture changes wait for the window");
        let again = ctx.run_ui(super::windowless_input(id), |_| {});
        super::set_aside(again, None);
    }

    /// Quitting before the next paint leaves the texture changes set aside for it. Dropping them
    /// must not trip egui's development check for texture changes nobody handled, which ended the
    /// app with a crash report.
    #[test]
    fn the_app_quits_with_texture_changes_no_window_painted() {
        let mut waiting = super::WaitingTextures::default();
        let output = egui::Context::default().run_ui(super::windowless_input(egui::ViewportId::ROOT), |_| {});
        super::set_aside(output, Some(&mut waiting));
        assert!(!waiting.0.is_empty(), "the first pass makes the font texture");
        drop(waiting);
    }

    /// How many letters of `output` have no ink in `letters`, and how many it has.
    fn blank_letters(letters: &egui::ColorImage, output: &egui::FullOutput) -> (usize, usize) {
        let (mut blank, mut all) = (0, 0);
        for shape in &output.shapes {
            let egui::Shape::Text(text) = &shape.shape else { continue };
            for glyph in text.galley.rows.iter().flat_map(|row| &row.glyphs).filter(|glyph| !glyph.uv_rect.is_nothing()) {
                let [left, top] = glyph.uv_rect.min.map(usize::from);
                let [right, bottom] = glyph.uv_rect.max.map(usize::from);
                let inked = (top..bottom.min(letters.height())).any(|y| (left..right.min(letters.width())).any(|x| letters[(x, y)].a() > 0));
                blank += usize::from(!inked);
                all += 1;
            }
        }
        (blank, all)
    }

    /// What the painter does with the waiting changes, for the texture of letters alone.
    fn paint_letters(letters: &mut egui::ColorImage, waiting: &mut super::WaitingTextures) {
        let mut changes = std::mem::take(&mut waiting.0);
        for change in changes.set.remove(&egui::TextureId::default()).into_iter().flatten() {
            let egui::ImageData::Color(image) = &change.image;
            let Some([left, top]) = change.pos else {
                *letters = image.as_ref().clone();
                continue;
            };
            assert!(left + image.width() <= letters.width() && top + image.height() <= letters.height(), "the change lies in the texture");
            for y in 0..image.height() {
                for x in 0..image.width() {
                    letters[(left + x, top + y)] = image[(x, y)];
                }
            }
        }
        changes.clear();
    }

    /// #28325, #32040: the Assistant opens in its own window, whose first pass runs inside the main
    /// window's before the window exists. The main window, which paints first, has all the letters
    /// it laid out, before and after that pass, and still does when the second window goes away
    /// without a paint.
    #[test]
    fn a_second_window_leaves_the_main_window_its_letters() {
        const SIDE: Option<usize> = Some(16384);
        let ctx = egui::Context::default();
        let second = egui::ViewportId::from_hash_of("the Assistant's window");
        let mut waiting = super::WaitingTextures::default();
        let mut letters = egui::ColorImage::default();
        for frame in 0..6 {
            // The main window's: `egui_winit` gives the texture side with a window's first input only.
            let mut input = super::windowless_input(egui::ViewportId::ROOT);
            input.max_texture_side = SIDE.filter(|_| frame == 0);
            let mut output = ctx.run_ui(input, |ui| {
                ui.label(format!("before {}", ["abc", "def", "ghi", "jkl", "mno", "pqr"][frame]));
                if frame == 2 {
                    let inner = super::with_texture_side(super::windowless_input(second), SIDE);
                    let output = ui.ctx().run_ui(super::at_running_pass(ui.ctx(), inner), |ui| {
                        ui.label("ASSISTANT");
                    });
                    super::set_aside(output, Some(&mut waiting));
                }
                ui.label(format!("after {}", ["ABC", "DEF", "GHI", "JKL", "MNO", "PQR"][frame]));
            });
            waiting.add(std::mem::take(&mut output.textures_delta));
            paint_letters(&mut letters, &mut waiting);
            let (blank, all) = blank_letters(&letters, &output);
            assert!(all > 10, "the main window shows its text");
            assert_eq!(blank, 0, "frame {frame}: {blank} of {all} letters are blank");
        }
    }

    /// #25444: exercise the runner callback, not just the input constructor. Before #24651's
    /// fix, a non-root viewport without a window panicked in RawInput::viewport before its UI
    /// ran. No design or GPU is needed to reproduce that backend invariant violation.
    #[test]
    fn a_windowless_immediate_callback_has_current_viewport_input() {
        let ctx = egui::Context::default();
        let id = egui::ViewportId::from_hash_of("design view before window creation");
        // Repeated passes also cover the period while a native window is still pending.
        for _ in 0..3 {
            let mut ran = false;
            super::run_without_window(
                &ctx,
                egui::ImmediateViewport {
                    ids: egui::ViewportIdPair::from_self_and_parent(id, egui::ViewportId::ROOT),
                    builder: egui::ViewportBuilder::default(),
                    viewport_ui_cb: Box::new(|ui| {
                        ui.input(|input| {
                            assert_eq!(input.raw.viewport_id, id);
                            assert!(input.raw.viewports.contains_key(&id));
                            assert!(!input.viewport().close_requested());
                        });
                        ran = true;
                    }),
                },
            );
            assert!(ran, "the runner must execute the immediate callback before a window exists");
        }
    }

    /// #24069: after a lost device is replaced, a pop-out window the new device gives no
    /// surface is opened again; the main window without one means no new device.
    #[test]
    fn a_pop_out_without_a_surface_on_the_new_device_is_opened_again() {
        assert_eq!(new_surface(false, false), NewSurface::Reopen, "a pop-out that can't draw is reopened, not left blank");
        assert_eq!(new_surface(false, true), NewSurface::Drawn);
        assert_eq!(new_surface(true, false), NewSurface::NoDevice, "the main window still needs its surface");
        assert_eq!(new_surface(true, true), NewSurface::Drawn);
    }

    /// Two windows show the same closed animation (the command search's list): it stays closed in
    /// the window opened later. On its own clock, which runs behind, each of that window's passes
    /// went back in time and opened it.
    #[test]
    fn an_animation_both_windows_show_stays_closed_in_the_newer_one() {
        let ctx = egui::Context::default();
        let began = Instant::now();
        let second = egui::ViewportId::from_hash_of("a view in its own window");
        // The later window's own clock is behind the main window's.
        for (id, open_for) in [(egui::ViewportId::ROOT, 20.0), (second, 0.1), (egui::ViewportId::ROOT, 20.1), (second, 0.2)] {
            let mut input = super::windowless_input(id);
            input.time = Some(open_for);
            let mut shown = None;
            let mut output = ctx.run_ui(super::on_clock(input, began), |ui| {
                shown = Some(ui.ctx().animate_bool_with_time(egui::Id::unique("list"), false, 0.12));
            });
            output.textures_delta.clear();
            assert_eq!(shown, Some(0.0), "the closed list shows in {id:?}, open for {open_for} s");
        }
    }

    /// The main window lays a frame out twice, and draws a second window inside each layout: the
    /// closed animation both show stays closed. When the second window's pass read the clock
    /// itself, the main window's second layout went back in time and opened it a little.
    #[test]
    fn a_frame_laid_out_twice_keeps_a_closed_animation_closed_in_both_windows() {
        let ctx = egui::Context::default();
        let began = Instant::now();
        let second = egui::ViewportId::from_hash_of("a view in its own window");
        let list = |ctx: &egui::Context| ctx.animate_bool_with_time(egui::Id::unique("list"), false, 0.12);
        let mut shown = Vec::new();
        for _ in 0..2 {
            let mut layouts = 0;
            let mut output = ctx.run_ui(super::on_clock(super::windowless_input(egui::ViewportId::ROOT), began), |ui| {
                layouts += 1;
                shown.push(("main", list(ui.ctx())));
                std::thread::sleep(Duration::from_millis(10));
                let inner = super::on_clock(super::windowless_input(second), began);
                let mut output = ui.ctx().run_ui(super::at_running_pass(ui.ctx(), inner), |ui| shown.push(("second", list(ui.ctx()))));
                output.textures_delta.clear();
                if layouts == 1 {
                    ui.ctx().request_discard("the frame is laid out twice");
                }
            });
            output.textures_delta.clear();
            assert_eq!(layouts, 2, "the main window laid the frame out twice");
        }
        assert!(shown.iter().all(|(_, open)| *open == 0.0), "the closed list shows: {shown:?}");
    }

    #[test]
    fn a_repaint_asked_for_during_the_last_pass_still_paints() {
        assert!(super::repaint_still_wanted(7, 7), "asked before the running pass ended");
        assert!(super::repaint_still_wanted(8, 7), "asked during the pass that just ended");
        assert!(!super::repaint_still_wanted(9, 7), "a later pass already met it");
    }

    #[test]
    fn a_hidden_or_minimized_window_is_painted_by_the_loop_when_due() {
        let now = Instant::now();
        let due = Some(now - Duration::from_millis(1));
        assert_eq!(due_repaint(due, now, true), DueRepaint::PaintInLoop, "the loop must paint a window the window system will not");
        assert_eq!(due_repaint(due, now, false), DueRepaint::AskWindow, "a visible window still asks the window system");
    }

    #[test]
    fn a_repaint_ahead_is_waited_for() {
        let now = Instant::now();
        let later = Some(now + Duration::from_millis(100));
        assert_eq!(due_repaint(later, now, true), DueRepaint::Wait);
        assert_eq!(due_repaint(None, now, true), DueRepaint::Wait);
    }

    #[test]
    fn a_window_the_system_does_not_ask_for_repaints_no_sooner_than_one_interval() {
        let now = Instant::now();
        let asked = now + Duration::from_millis(1);
        assert_eq!(
            throttled_repaint_at(now, asked, true),
            now + super::HIDDEN_WINDOW_REPAINT_INTERVAL,
            "a pass's own request cannot paint a hidden window in a loop"
        );
        assert_eq!(throttled_repaint_at(now, asked, false), asked, "a visible window keeps its time");
        let later = now + Duration::from_millis(500);
        assert_eq!(throttled_repaint_at(now, later, true), later, "a later request stays later");
    }

    /// The UI pass of a window showing a text box.
    fn text_box_pass(ctx: &egui::Context, events: Vec<egui::Event>) -> (egui::FullOutput, egui::Rect) {
        let raw =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, ..Default::default() };
        let mut text = String::new();
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(raw, |ui| rect = ui.add(egui::TextEdit::singleline(&mut text).id(egui::Id::unique("text box"))).rect);
        output.textures_delta.clear();
        (output, rect)
    }

    /// The pointer over the Assistant's text box, or a field of the Add agent dialog, flickered
    /// between the text cursor and the arrow while AI apps were connected: each control request
    /// runs a logic pass, whose output asks for the arrow. The window keeps the pointer of its
    /// last UI pass, and the logic pass's own commands still go through.
    #[test]
    fn a_logic_pass_keeps_the_pointer_of_the_last_ui_pass() {
        let ctx = egui::Context::default();
        let (_, rect) = text_box_pass(&ctx, Vec::new());
        let _ = text_box_pass(&ctx, vec![egui::Event::PointerMoved(rect.center())]);
        let (ui, _) = text_box_pass(&ctx, Vec::new());
        assert_eq!(ui.platform_output.cursor_icon, egui::CursorIcon::Text, "the text cursor over the text box");
        let pointer = super::Pointer::of(&ui.platform_output);

        let logic = ctx.run_logic(&egui::RawInput::default(), |ctx| ctx.copy_text("copied".into()));
        assert_eq!(logic.platform_output.cursor_icon, egui::CursorIcon::Default, "a logic pass alone asks for the arrow");

        let applied = super::keep_pointer(logic.platform_output, &pointer);
        assert_eq!(applied.cursor_icon, egui::CursorIcon::Text, "the pointer stays the text cursor");
        assert_eq!(applied.commands, vec![egui::OutputCommand::CopyText("copied".into())], "the logic pass's copy still happens");
    }

    /// An app whose input hook adds the events queued for its next pass, as the control channel
    /// queues a click, and which notes the events each UI pass reads.
    #[derive(Default)]
    struct QueuedInput {
        queued: Vec<egui::Event>,
        logic_runs: usize,
        read: Vec<egui::Event>,
    }

    impl super::App for QueuedInput {
        fn logic(&mut self, _ctx: &egui::Context, _frame: &super::Frame<'_>) {
            self.logic_runs += 1;
        }
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &super::Frame<'_>) {
            self.read.extend(ui.input(|i| i.events.clone()));
        }
        fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
            raw.events.append(&mut self.queued);
        }
    }

    /// #25780: a control request between frames runs a logic pass. That pass read no input, yet
    /// the app's input hook ran on it and took the queued click, so no pass ever saw the click.
    /// The queued events reach the next painted pass.
    #[test]
    fn a_logic_pass_leaves_queued_input_for_the_next_painted_pass() {
        use super::App;
        let ctx = egui::Context::default();
        let at = egui::pos2(20.0, 30.0);
        let click = vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ];
        let mut app = QueuedInput { queued: click.clone(), ..Default::default() };

        let _ = super::logic_pass(&mut app, &ctx, None, Default::default());
        assert_eq!(app.logic_runs, 1, "the logic pass runs the app's logic");

        // The main window's next pass, as `Runner::paint` runs it.
        let mut input = egui::RawInput::default();
        app.raw_input_hook(&ctx, &mut input);
        let output = ctx.run_ui(input, |ui| {
            let frame = super::Frame { render_state: None };
            app.logic(ui.ctx(), &frame);
            app.ui(ui, &frame);
        });
        super::set_aside(output, None);
        assert_eq!(app.read, click, "the painted pass reads the click queued before the logic pass");
    }

    /// #32521: a panel moved into its own window by the `panel.popout` command opens its window
    /// hidden, then shows it with a builder made visible once the window exists. That builder
    /// change's `Visible(true)` went to the commands kept for a window not opened yet, so it was
    /// never applied and the window stayed hidden. A viewport with a window takes it at once; one
    /// without keeps it until its window opens.
    #[test]
    fn a_builder_made_visible_shows_a_window_that_already_exists() {
        use egui::{ViewportBuilder, ViewportCommand};
        let mut builder = ViewportBuilder::default().with_title("History").with_visible(false);
        let (commands, recreate) = builder.patch(ViewportBuilder::default().with_title("History").with_visible(true));
        assert!(!recreate, "showing a window keeps it");
        assert_eq!(commands, vec![ViewportCommand::Visible(true)], "the builder change asks to show the window");

        let mut deferred = Vec::new();
        let now = super::commands_now(true, commands.clone(), &mut deferred);
        assert_eq!(now, vec![ViewportCommand::Visible(true)], "a window that exists is shown at once");
        assert!(deferred.is_empty(), "nothing waits for a window that is already open");

        let now = super::commands_now(false, commands, &mut deferred);
        assert!(now.is_empty(), "no window to show yet");
        assert_eq!(deferred, vec![ViewportCommand::Visible(true)], "the window shows once it opens");
    }

    /// #33467: the main window's saved size is in points, measured at the app's zoom (its
    /// interface scale). The context the window opens with holds the last run's memory, zoom
    /// included, so the saved points give back the size the window closed at. A context at zoom 1
    /// opened it smaller by the scale on every start (1200 wide at 110 %, then 1091, then 992).
    #[test]
    fn the_main_window_opens_at_the_size_it_closed_at_with_an_interface_scale() {
        use egui::ViewportBuilder;
        use winit::dpi::Size;
        let mut memory = egui::Memory::default();
        memory.options.zoom_factor = 1.1;
        // A window 1200 x 800 at zoom 1.1, as `WindowSettings::from_window` saves it.
        let saved = egui::vec2(1200.0, 800.0) / 1.1;
        let opens_at = |ctx: &egui::Context| match egui_winit::create_winit_window_attributes(ctx, ViewportBuilder::default().with_inner_size(saved))
            .inner_size
        {
            Some(Size::Logical(size)) => (size.width, size.height),
            other => panic!("a logical size is asked for, got {other:?}"),
        };
        let near = |(w, h): (f64, f64), (ew, eh): (f64, f64)| (w - ew).abs() < 0.01 && (h - eh).abs() < 0.01;

        let ctx = super::new_context(Some(memory));
        assert!((ctx.zoom_factor() - 1.1).abs() < f32::EPSILON, "the saved zoom is in place before a window opens");
        let size = opens_at(&ctx);
        assert!(near(size, (1200.0, 800.0)), "opens at the size it closed at, got {size:?}");

        // No saved memory (a first start): zoom 1, the points are the size.
        let first = opens_at(&super::new_context(None));
        assert!(near(first, (f64::from(saved.x), f64::from(saved.y))), "got {first:?}");
        assert!(!ctx.embed_viewports(), "pop-outs open as windows of their own, memory or not");

        // A damaged settings file: a zoom that is not a positive number is taken as 1.
        for bad in [0.0, -1.1, f32::NAN, f32::INFINITY] {
            let mut memory = egui::Memory::default();
            memory.options.zoom_factor = bad;
            let zoom = super::new_context(Some(memory)).zoom_factor();
            assert!((zoom - 1.0).abs() < f32::EPSILON, "saved zoom {bad} opens at {zoom}");
        }
    }

    /// #19251: a 960 x 600 window on the main monitor (1920 x 1080, scale 1) opens there again,
    /// although a 3840 x 2160 monitor of scale 3 stands to its right.
    #[test]
    fn a_window_opens_on_the_monitor_it_was_closed_on() {
        use egui::{Rect, pos2, vec2};
        let main = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0));
        let second = Rect::from_min_size(pos2(1920.0, 0.0), vec2(3840.0, 2160.0));
        let window = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(960.0, 600.0));
        let both = [main, second];
        assert!(super::stands_on_a_monitor(window(0.0, 27.0), &both), "the reporter's window");
        assert!(super::stands_on_a_monitor(window(1920.0, 27.0), &both), "on the second monitor");
        assert!(super::stands_on_a_monitor(window(1500.0, 27.0), &both), "over both, its middle on the second");
        assert!(super::stands_on_a_monitor(window(-7.0, 0.0), &both), "a few pixels past the edge");

        assert!(!super::stands_on_a_monitor(window(1920.0, 27.0), &[main]), "the second monitor is gone");
        assert!(!super::stands_on_a_monitor(window(1500.0, 27.0), &[main]), "its middle was on the one that is gone");
        assert!(
            !super::stands_on_a_monitor(window(100.0, -200.0), &both),
            "its title bar is above the screen, also once a maximized window is restored"
        );
        assert!(!super::stands_on_a_monitor(window(-32000.0, -32000.0), &both), "parked by Windows");
        assert!(!super::stands_on_a_monitor(window(0.0, 27.0), &[]), "no monitors");
    }

    /// `closing` runs while the windows still show; the save and `on_exit` run once they are
    /// hidden (#25422). Without an app the windows are still hidden.
    #[test]
    fn closing_runs_before_the_windows_are_hidden() {
        use std::cell::RefCell;
        struct Noting<'a>(&'a RefCell<Vec<&'static str>>);
        impl super::App for Noting<'_> {
            fn ui(&mut self, _ui: &mut egui::Ui, _frame: &super::Frame<'_>) {}
            fn closing(&mut self) {
                self.0.borrow_mut().push("closing");
            }
            fn save(&mut self) {
                self.0.borrow_mut().push("save");
            }
            fn on_exit(&mut self) {
                self.0.borrow_mut().push("on_exit");
            }
        }
        let calls = RefCell::new(Vec::new());
        super::close_down(Some(&mut Noting(&calls)), None, || calls.borrow_mut().push("hide"));
        assert_eq!(*calls.borrow(), ["closing", "hide", "save", "on_exit"]);
        calls.borrow_mut().clear();
        super::close_down(None, None, || calls.borrow_mut().push("hide"));
        assert_eq!(*calls.borrow(), ["hide"]);
    }

    /// An app that closes as SolidCraft's does: once it may quit it asks the main window to
    /// close, and it cancels a close while it may not.
    struct Quitting {
        may_quit: bool,
    }

    impl super::App for Quitting {
        fn logic(&mut self, ctx: &egui::Context, _frame: &super::Frame<'_>) {
            if ctx.input(|i| i.viewport().close_requested()) && !self.may_quit {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            if self.may_quit {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        fn ui(&mut self, _ui: &mut egui::Ui, _frame: &super::Frame<'_>) {}
    }

    /// Whether a logic pass of `app`, with the main window asked to close or not, ends the loop.
    fn logic_pass_closes(app: &mut Quitting, ctx: &egui::Context, close_requested: bool) -> (bool, Vec<egui::ViewportCommand>) {
        use egui::ViewportId;
        let mut info = egui::ViewportInfo::default();
        if close_requested {
            info.events.push(egui::ViewportEvent::Close);
        }
        let viewports = std::iter::once((ViewportId::ROOT, info)).collect();
        let output = super::logic_pass(app, ctx, None, viewports);
        let commands = output.viewport_commands.get(&ViewportId::ROOT).cloned().unwrap_or_default();
        (super::close_goes_ahead(close_requested, Some(&commands)), commands)
    }

    /// #35638: a stop signal closes the app through logic passes alone when the compositor gives
    /// the window no frames (Wayland: a covered window). The pass that sees the stop asks the main
    /// window to close; the next logic pass sees the close and, not cancelled, ends the loop as a
    /// painted pass does. Before, only a painted pass ended it, and the app stayed open.
    #[test]
    fn a_logic_pass_closes_the_main_window_unless_the_app_cancels() {
        let ctx = egui::Context::default();
        let mut app = Quitting { may_quit: true };
        let (closes, commands) = logic_pass_closes(&mut app, &ctx, false);
        assert!(!closes, "no close was asked for yet");
        assert!(commands.contains(&egui::ViewportCommand::Close), "the app asks the window to close");
        let (closes, _) = logic_pass_closes(&mut app, &ctx, true);
        assert!(closes, "the next logic pass closes the window");

        let mut unsaved = Quitting { may_quit: false };
        let (closes, commands) = logic_pass_closes(&mut unsaved, &ctx, true);
        assert!(commands.contains(&egui::ViewportCommand::CancelClose));
        assert!(!closes, "a close the app cancels keeps the window open");
        assert!(!super::close_goes_ahead(true, Some(&[egui::ViewportCommand::CancelClose])));
        assert!(super::close_goes_ahead(true, None), "nothing said: the close goes ahead");
    }

    #[test]
    fn only_a_hidden_or_minimized_window_paints_without_a_request() {
        assert!(paints_without_redraw_request(Some(false), Some(false)), "hidden");
        assert!(paints_without_redraw_request(Some(true), Some(true)), "minimized");
        assert!(!paints_without_redraw_request(Some(true), Some(false)), "visible");
        assert!(!paints_without_redraw_request(None, None), "unknown on this platform");
    }
}
