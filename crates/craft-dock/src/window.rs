//! The guest's own top-level window, for while its host has undocked it (feature `undock`).
//!
//! The window shows the same egui context and draws with the same device and renderer as the
//! host's panel did: only where the input comes from and where the frame goes change. winit allows
//! one event loop per process (macOS strictly), so the loop is made on the first undock and kept
//! for the process's life; each undock opens a window and each dock closes it (Wayland cannot hide
//! a window). The runner pumps the loop ([`OwnWindow::pump`]) and has whatever else it waits on
//! wake it ([`OwnWindow::start`]).
//!
//! The event loop must be made on the main thread (macOS), as the guest's runner is. While the user
//! drags or resizes the window, macOS and Windows hold the pump in their own modal loop: nothing
//! else the runner does happens until the drag ends.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui_wgpu::wgpu;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{Window, WindowAttributes, WindowId};

use crate::{Error, Result};

/// What the window's events since the last [`OwnWindow::pump`] ask of the runner.
#[derive(Default)]
pub(crate) struct Pumped {
    /// Input arrived or the window changed: run a pass.
    pub changed: bool,
    /// The user closed the window: the guest goes back into its host, which decides when.
    pub close_requested: bool,
    /// The window system asks for the frame [`OwnWindow::request_frame`] asked for (on Wayland, once
    /// the compositor will show it): draw it now.
    pub redraw: bool,
}

/// The GPU objects the window draws with: the guest's, the same as for the host's panel.
pub(crate) struct Gpu<'a> {
    pub instance: &'a wgpu::Instance,
    pub adapter: &'a wgpu::Adapter,
    pub device: &'a wgpu::Device,
}

/// The window's next texture to draw into (`F`), or why there is none this time.
pub(crate) enum Acquired<F = wgpu::SurfaceTexture> {
    Frame {
        frame: F,
        size: [u32; 2],
    },
    /// The window is hidden or busy: nothing to draw until something changes.
    Skipped,
    /// The surface was configured afresh: draw again at once.
    Again,
}

/// The event loop, once made, and the window while the guest is undocked.
#[derive(Default)]
pub(crate) struct OwnWindow {
    event_loop: Option<EventLoop<()>>,
    /// The loop exited (its display connection is gone): no window can open any more.
    ended: bool,
    handler: Handler,
}

/// The event loop's side: the open window and what its events asked for.
#[derive(Default)]
struct Handler {
    /// The window to open on the next pump, made inside the loop as winit requires.
    opening: Option<WindowAttributes>,
    opened: Option<std::result::Result<Window, String>>,
    open: Option<Open>,
    pumped: Pumped,
}

/// An open window: its surface on the guest's device and the egui-winit state that turns its
/// events into egui input.
struct Open {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// The surface reported itself suboptimal: configure it before the next frame.
    reconfigure: bool,
    input: egui_winit::State,
    info: egui::ViewportInfo,
}

impl OwnWindow {
    /// Whether the window is open.
    pub fn is_open(&self) -> bool {
        self.handler.open.is_some()
    }

    /// Make the event loop if there is none yet. Returns, the first time only, what wakes it from
    /// another thread: the runner hands it to whatever else it waits on.
    pub fn start(&mut self) -> Result<Option<impl Fn() + Send + Sync + 'static>> {
        if self.ended {
            return Err(Error("the window's event loop has ended".into()));
        }
        if self.event_loop.is_some() {
            return Ok(None);
        }
        // winit makes the loop on the main thread only (macOS requires it): elsewhere it panics.
        if std::thread::current().name() != Some("main") {
            return Err(Error("a window's event loop is made on the main thread, which this runner is not on".into()));
        }
        let event_loop = new_event_loop()?;
        let proxy: Mutex<EventLoopProxy<()>> = Mutex::new(event_loop.create_proxy());
        self.event_loop = Some(event_loop);
        Ok(Some(move || {
            if let Ok(proxy) = proxy.lock() {
                // A loop that is gone has nobody left to wake.
                let _ = proxy.send_event(());
            }
        }))
    }

    /// Open the window `builder` describes (the one the app has on its own: its title, decorations,
    /// app id, icon and sizes), at `rect` when given (screen points; where the host showed the
    /// panel), drawing in `format` with `gpu`, its input going to `ctx`. Call [`OwnWindow::start`]
    /// first.
    pub fn open(
        &mut self,
        gpu: &Gpu<'_>,
        ctx: &egui::Context,
        format: wgpu::TextureFormat,
        builder: &egui::ViewportBuilder,
        rect: Option<egui::Rect>,
    ) -> Result<()> {
        if self.is_open() {
            return Ok(());
        }
        let Some(event_loop) = &mut self.event_loop else { return Err(Error("the window's event loop has not started".into())) };
        let mut builder = builder.clone();
        if let Some(rect) = rect {
            // The builder's points are the context's: the window system's, divided by its zoom.
            let zoom = ctx.zoom_factor();
            builder = builder.with_position(rect.min / zoom).with_inner_size(rect.size() / zoom);
        }
        self.handler.opening = Some(egui_winit::create_winit_window_attributes(ctx, builder.clone()));
        let status = event_loop.pump_app_events(Some(Duration::ZERO), &mut self.handler);
        self.handler.opening = None;
        self.note_exit(status);
        let window = match self.handler.opened.take() {
            Some(Ok(window)) => Arc::new(window),
            Some(Err(e)) => return Err(Error(format!("the window could not open: {e}"))),
            None => return Err(Error("the window did not open".into())),
        };
        // What the attributes could not carry: sizes in the window's own pixels, now it has a scale.
        egui_winit::apply_viewport_builder_to_window(ctx, &window, &builder);

        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| Error(format!("the window has no surface: {e}")))?;
        if !gpu.adapter.is_surface_supported(&surface) {
            return Err(Error(format!("{} cannot present to a window on this display", gpu.adapter.get_info().name)));
        }
        if !surface.get_capabilities(gpu.adapter).formats.contains(&format) {
            return Err(Error(format!("the window cannot show {format:?}, the format the app draws in")));
        }
        let size = window.inner_size();
        let Some(default) = surface.get_default_config(gpu.adapter, size.width.max(1), size.height.max(1)) else {
            return Err(Error("the GPU cannot present to the window".into()));
        };
        // The panel's format, so the renderer and the app's paint callbacks draw into it unchanged.
        let config = wgpu::SurfaceConfiguration { format, present_mode: wgpu::PresentMode::AutoVsync, view_formats: Vec::new(), ..default };
        surface.configure(gpu.device, &config);
        let max_texture_side = gpu.device.limits().max_texture_dimension_2d as usize;
        let mut input = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_texture_side),
        );
        // Its first events (its focus) came before it was handed to the loop's handler.
        input.egui_input_mut().focused = window.has_focus();
        let mut info = egui::ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, ctx, &window, true);
        self.handler.open = Some(Open { window, surface, config, reconfigure: false, input, info });
        Ok(())
    }

    /// Close the window. The event loop stays for the next undock.
    pub fn close(&mut self) {
        self.handler.open = None;
        // A closed window's last events reach nobody.
        if let Some(event_loop) = &mut self.event_loop {
            let status = event_loop.pump_app_events(Some(Duration::ZERO), &mut self.handler);
            self.note_exit(status);
        }
        self.handler.pumped = Pumped::default();
    }

    /// Wait up to `timeout` for the window's events, or for whatever [`OwnWindow::start`]'s waker
    /// wakes it. `None`, without waiting, while there is no event loop to wait on (before the first
    /// undock, or after the loop ended): the runner then waits on its own.
    pub fn pump(&mut self, timeout: Duration) -> Option<Pumped> {
        let event_loop = self.event_loop.as_mut().filter(|_| !self.ended)?;
        let status = event_loop.pump_app_events(Some(timeout), &mut self.handler);
        self.note_exit(status);
        Some(std::mem::take(&mut self.handler.pumped))
    }

    /// The loop exits only when its display connection is gone: the window goes with it, and the
    /// user's view of it, so it counts as closed.
    fn note_exit(&mut self, status: PumpStatus) {
        if let PumpStatus::Exit(code) = status {
            log::warn!("the window's event loop ended ({code})");
            self.ended = true;
            if self.handler.open.take().is_some() {
                self.handler.pumped.close_requested = true;
            }
        }
    }

    /// Ask the window system for a frame: it answers with [`Pumped::redraw`] when it will show one.
    /// A window it does not show (hidden, on another workspace) gets none, and a frame drawn into
    /// it anyway could wait forever to be presented.
    pub fn request_frame(&self) {
        if let Some(open) = &self.handler.open {
            open.window.request_redraw();
        }
    }

    /// The input of the next pass, from the window's events since the last.
    pub fn take_input(&mut self, ctx: &egui::Context) -> Option<egui::RawInput> {
        let open = self.handler.open.as_mut()?;
        egui_winit::update_viewport_info(&mut open.info, ctx, &open.window, false);
        open.input.egui_input_mut().viewports.insert(egui::ViewportId::ROOT, open.info.clone());
        Some(open.input.take_egui_input(&open.window))
    }

    /// Carry out what the pass asked of the window: its cursor, clipboard, IME and links, and the
    /// app's viewport commands (title, size, drag). The app's `Close` is the runner's to handle;
    /// requests answered with an event (screenshots) are not served.
    pub fn handle_output(&mut self, ctx: &egui::Context, output: egui::PlatformOutput, commands: &[egui::ViewportCommand]) {
        let Some(open) = &mut self.handler.open else { return };
        open.input.handle_platform_output(&open.window, output);
        let commands = commands.iter().filter(|command| **command != egui::ViewportCommand::Close).cloned();
        egui_winit::process_viewport_commands(ctx, &mut open.info, commands, &open.window, &mut Vec::new());
    }

    /// The window's next texture to draw into.
    pub fn acquire(&mut self, gpu: &Gpu<'_>) -> Result<Acquired> {
        let Some(open) = &mut self.handler.open else { return Ok(Acquired::Skipped) };
        let inner = open.window.inner_size();
        // A minimized window has no pixels to draw.
        if inner.width == 0 || inner.height == 0 {
            return Ok(Acquired::Skipped);
        }
        let size = [inner.width, inner.height];
        if std::mem::take(&mut open.reconfigure) || size != [open.config.width, open.config.height] {
            [open.config.width, open.config.height] = size;
            open.surface.configure(gpu.device, &open.config);
        }
        match open.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Ok(Acquired::Frame { frame, size }),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                open.reconfigure = true;
                Ok(Acquired::Frame { frame, size })
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Ok(Acquired::Skipped),
            wgpu::CurrentSurfaceTexture::Outdated => {
                open.reconfigure = true;
                Ok(Acquired::Again)
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                open.surface = gpu.instance.create_surface(open.window.clone()).map_err(|e| Error(format!("the window lost its surface: {e}")))?;
                open.reconfigure = true;
                Ok(Acquired::Again)
            }
            wgpu::CurrentSurfaceTexture::Validation => Err(Error("the window's surface failed validation".into())),
        }
    }

    /// Show a frame drawn into the texture from [`OwnWindow::acquire`].
    pub fn present(&self, queue: &wgpu::Queue, frame: wgpu::SurfaceTexture) {
        if let Some(open) = &self.handler.open {
            open.window.pre_present_notify();
        }
        queue.present(frame);
    }
}

fn new_event_loop() -> Result<EventLoop<()>> {
    let mut builder = EventLoop::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        // Its window is one more window of the app the user started (the host): no icon of its own
        // in the Dock and no menu bar of its own.
        builder.with_activation_policy(ActivationPolicy::Accessory).with_default_menu(false);
    }
    builder.build().map_err(|e| Error(format!("the window's event loop could not start: {e}")))
}

impl Handler {
    fn open_pending(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(attributes) = self.opening.take() {
            self.opened = Some(event_loop.create_window(attributes).map_err(|e| e.to_string()));
        }
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.open_pending(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.open_pending(event_loop);
    }

    // Woken from another thread: the runner looks at what woke it once the pump returns.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, (): ()) {}

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(open) = &mut self.open else { return };
        if open.window.id() != window_id {
            return;
        }
        match &event {
            WindowEvent::CloseRequested => self.pumped.close_requested = true,
            WindowEvent::RedrawRequested => self.pumped.redraw = true,
            // egui-winit asks for no repaint on these, but the frame must be drawn at the new scale.
            WindowEvent::ScaleFactorChanged { .. } => self.pumped.changed = true,
            _ => {}
        }
        if open.input.on_window_event(&open.window, &event).repaint {
            self.pumped.changed = true;
        }
    }
}
