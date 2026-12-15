//! egui glue for both roles.
//!
//! - [`OffscreenUi`] (guest): runs an egui interface with no window, drawing each frame into one
//!   of the guest's shared textures. The interface code is the same closure the app would hand
//!   to a window. Undocked, the same interface shows in a window of its own instead.
//! - [`GuestPanel`] (host): shows a guest's latest frame in a rectangle of the host's interface
//!   and forwards the pointer and keyboard to it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::mutex::RwLock;
use egui_wgpu::wgpu;

use crate::Result;
use crate::guest::Guest;
use crate::host::Host;
use crate::protocol::{Role, Surface};
use crate::surface;
use crate::window::{Acquired, Gpu, OwnWindow, Pumped};

// ---------------------------------------------------------------------------------------------
// Guest side
// ---------------------------------------------------------------------------------------------

pub struct OffscreenUi {
    pub ctx: egui::Context,
    /// Shared with the app through [`OffscreenUi::render_state`], so its paint callbacks keep their
    /// resources in it as they would in a window's.
    renderer: Arc<RwLock<egui_wgpu::Renderer>>,
    options: egui_wgpu::RendererOptions,
    /// Each surface's multisampled colour and depth targets, sized like its textures.
    targets: HashMap<Surface, Targets>,
    started: Instant,
    /// Input the host forwarded, by the surface it is for.
    events: Vec<(Surface, egui::Event)>,
    focused: bool,
    /// The window the interface shows in when undocked: the one the app has on its own.
    own_window: egui::ViewportBuilder,
    /// The window while undocked, and its MSAA and depth targets.
    window: OwnWindow,
    window_targets: Option<Targets>,
    /// The interface moved between the panel and the window since the last pass: the pointer left
    /// the place it was in.
    moved: bool,
}

/// Where one pass of the interface is drawn: the runner's choice, from where the guest shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Run the pass without drawing (a last pass before leaving, or a save while no frame is due).
    Nothing,
    /// Only the parts the host placed on their own: the host hides the panel.
    Parts,
    /// The panel, into its pool texture `index`, and the placed parts.
    Panel(usize),
    /// The guest's own window, the whole interface in it: the host undocked the guest.
    Window,
}

/// The attachments a pass needs beside the shared texture it ends in.
struct Targets {
    size: (u32, u32),
    /// Drawn into and resolved into the shared texture, when the app draws with MSAA.
    msaa: Option<wgpu::TextureView>,
    depth: Option<wgpu::TextureView>,
}

/// What one pass of the interface asked for.
pub struct FrameOutput {
    /// How soon egui wants to run again (animations ask for "at once", idle for `Duration::MAX`).
    pub repaint_delay: Duration,
    /// The root viewport's commands (a `Close` from the app, for example).
    pub commands: Vec<egui::ViewportCommand>,
    /// Text the app copied or cut.
    pub copied: Option<String>,
    /// What became of a pass drawn into the window ([`Target::Window`]).
    pub window: Option<WindowFrame>,
}

/// What became of a pass drawn into the guest's own window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowFrame {
    /// It shows.
    Presented,
    /// The window showed nothing this time (hidden, minimized, or its surface just remade).
    Skipped,
    /// The window failed, and the interface went back into the host's surfaces by itself.
    Failed(String),
}

impl OffscreenUi {
    /// An egui interface drawn at one sample with no depth buffer; undocked, in the window
    /// `own_window` describes.
    pub fn new(guest: &Guest, own_window: egui::ViewportBuilder) -> Self {
        Self::with_options(guest, own_window, egui_wgpu::RendererOptions::default())
    }

    /// An egui interface drawn as a window with these renderer options would be: the same MSAA
    /// sample count and depth format, which an app's paint callbacks build their pipelines for.
    /// Undocked, it shows in the window `own_window` describes: the one the app has on its own.
    pub fn with_options(guest: &Guest, own_window: egui::ViewportBuilder, options: egui_wgpu::RendererOptions) -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(if guest.dark_mode { egui::Theme::Dark } else { egui::Theme::Light });
        crate::surfaces::install();
        let renderer = egui_wgpu::Renderer::new(&guest.device, surface::FORMAT, options);
        Self {
            ctx,
            renderer: Arc::new(RwLock::new(renderer)),
            options,
            targets: HashMap::new(),
            started: Instant::now(),
            events: Vec::new(),
            focused: false,
            own_window,
            window: OwnWindow::default(),
            window_targets: None,
            moved: false,
        }
    }

    /// Undock: show the interface in a top-level window of its own, at `rect` in screen points when
    /// given (where the host showed the panel). It draws with the same device, renderer and egui
    /// context, so the app's state is untouched; nothing is drawn into the host's surfaces until
    /// [`OffscreenUi::dock`]. Fails, staying docked, when no window can be opened.
    pub(crate) fn undock(&mut self, guest: &Guest, rect: Option<egui::Rect>) -> Result<()> {
        if let Some(wake) = self.window.start()? {
            guest.wake_with(wake)?;
        }
        self.window.open(&gpu(guest), &self.ctx, surface::FORMAT, &self.own_window, rect)?;
        // What the host forwarded was for a panel it no longer shows.
        self.events.clear();
        self.moved = true;
        // The host's uncovered rectangle is its panel's; the window is all the app's.
        crate::surfaces::give_clear(&self.ctx, None);
        crate::undock::set_undocked(&self.ctx, Some(guest.host.name.clone()));
        Ok(())
    }

    /// Dock: close the window; the interface draws into the host's surfaces again.
    pub(crate) fn dock(&mut self) {
        self.window.close();
        self.window_targets = None;
        // The host says when the panel has the keyboard again.
        self.focused = false;
        self.moved = true;
        crate::undock::set_undocked(&self.ctx, None);
    }

    /// Whether the interface shows in its own window.
    pub fn undocked(&self) -> bool {
        self.window.is_open()
    }

    /// Wait up to `timeout` for the window's events or the host's channel ([`OwnWindow::pump`]):
    /// `None`, without waiting, until the interface was first undocked.
    pub(crate) fn pump_window(&mut self, timeout: Duration) -> Option<Pumped> {
        self.window.pump(timeout)
    }

    /// Ask the window system for the window's next frame ([`OwnWindow::request_frame`]).
    pub(crate) fn request_window_frame(&self) {
        self.window.request_frame();
    }

    /// What eframe hands an app as `CreationContext::wgpu_render_state` and
    /// `Frame::wgpu_render_state`: the guest's device and this interface's renderer.
    pub fn render_state(&self, guest: &Guest) -> egui_wgpu::RenderState {
        egui_wgpu::RenderState {
            adapter: guest.adapter.clone(),
            available_adapters: vec![guest.adapter.clone()],
            instance: guest.instance.clone(),
            device: guest.device.clone(),
            queue: guest.queue.clone(),
            target_format: surface::FORMAT,
            renderer: self.renderer.clone(),
        }
    }

    /// Queue input the host forwarded for the panel; it is consumed by the next frame.
    pub fn push_input(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.push_input_on(Surface::Panel, events, focused);
    }

    /// Queue input the host forwarded for `surface`; it is consumed by the next frame.
    pub fn push_input_on(&mut self, surface: Surface, events: Vec<egui::Event>, focused: bool) {
        // Undocked, the host shows none of the guest's surfaces: input comes from the window.
        if self.undocked() {
            return;
        }
        self.events.extend(events.into_iter().map(|event| (surface, event)));
        self.focused = focused;
    }

    /// Drop the input queued for `surface`, which is no longer shown (a part taken back).
    pub fn forget_input(&mut self, surface: Surface) {
        self.events.retain(|(of, _)| *of != surface);
    }

    /// Run the interface once and draw it into `target` (a pool texture is then handed to the
    /// host). Returns how soon egui wants to be run again (animations ask for "at once").
    pub fn frame(&mut self, guest: &mut Guest, target: Target, mut add_ui: impl FnMut(&mut egui::Ui)) -> Result<FrameOutput> {
        self.frame_with(guest, target, [0.0, 0.0, 0.0, 1.0], |ctx, input| ctx.run_ui(input, |ui| add_ui(ui)))
    }

    /// [`OffscreenUi::frame`] for a caller that runs the pass itself: `run` gets the context and
    /// this frame's input and returns egui's output (an eframe app's `raw_input_hook`, `logic` and
    /// `ui` all go there). The frame is cleared to `clear` (linear RGBA, as `App::clear_color`).
    /// egui's texture changes are applied whatever the target, [`Target::Nothing`] included.
    ///
    /// Docked, the parts the host placed on their own (feature `surfaces`) are drawn in the same
    /// pass, as the app shows them ([`crate::surfaces::show`]), each into a free texture of its own.
    /// Undocked, the input is the window's and the parts are drawn inside the interface.
    pub fn frame_with(
        &mut self,
        guest: &mut Guest,
        target: Target,
        clear: [f32; 4],
        run: impl FnOnce(&egui::Context, egui::RawInput) -> egui::FullOutput,
    ) -> Result<FrameOutput> {
        // The camera this pass draws the 3D layer from: a newer one may arrive while it runs.
        let camera = guest.camera();
        let undocked = self.undocked();
        let (mut input, parts) = match self.window.take_input(&self.ctx) {
            // One clock for the context, docked or not.
            Some(input) => (egui::RawInput { time: Some(self.started.elapsed().as_secs_f64()), ..input }, Vec::new()),
            None => {
                let input = self.input_for(guest, Surface::Panel, egui::ViewportId::ROOT, guest.size());
                (input, self.parts_input(guest))
            }
        };
        if std::mem::take(&mut self.moved) {
            input.events.insert(0, egui::Event::PointerGone);
        }
        crate::surfaces::begin_pass(&self.ctx, parts);
        let mut output = run(&self.ctx, input);
        let mut parts = crate::surfaces::end_pass(&self.ctx);

        let commands = output.viewport_output.remove(&egui::ViewportId::ROOT).map(|root| (root.repaint_delay, root.commands));
        let (mut repaint_delay, commands) = commands.unwrap_or((Duration::MAX, Vec::new()));
        for part in &parts {
            if let Some(viewport) = part.role.and_then(|role| part.output.viewport_output.get(&crate::surfaces::viewport_id(role))) {
                repaint_delay = repaint_delay.min(viewport.repaint_delay);
            }
        }
        let copied = std::iter::once(&output).chain(parts.iter().map(|part| &part.output)).find_map(|output| {
            output.platform_output.commands.iter().find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
        });
        // The window carries out the cursor, the clipboard, the IME and the app's commands itself:
        // what the app copied is on the system's clipboard already.
        let copied = copied.filter(|_| !undocked);
        if undocked {
            self.window.handle_output(&self.ctx, std::mem::take(&mut output.platform_output), &commands);
        }

        // Both lists of every pass must be drained: this egui's `TexturesDelta` asserts on drop
        // that nothing in it was left unapplied. Every texture is set before anything is drawn, and
        // freed after. The parts' passes ran inside the app's and ended first, so their changes are
        // the older ones: they go first, or a font atlas the app's pass rebuilt after them would
        // get their stale glyphs written over it.
        {
            let mut renderer = self.renderer.write();
            for delta in parts.iter_mut().map(|part| &mut part.output.textures_delta).chain(std::iter::once(&mut output.textures_delta)) {
                for (id, deltas) in delta.set.drain() {
                    for delta in deltas {
                        renderer.update_texture(&guest.device, &guest.queue, id, &delta);
                    }
                }
            }
        }
        let mut freed: Vec<egui::TextureId> = output.textures_delta.free.drain().collect();
        for part in &mut parts {
            freed.extend(part.output.textures_delta.free.drain());
        }

        let shapes = std::mem::take(&mut output.shapes);
        let mut window = None;
        let drawn = match target {
            Target::Window => {
                window = Some(match self.draw_window(guest, shapes, output.pixels_per_point, clear) {
                    Ok(Acquired::Again) => {
                        repaint_delay = Duration::ZERO;
                        WindowFrame::Skipped
                    }
                    // Nothing to draw into until the window changes, which its events say.
                    Ok(Acquired::Skipped) => {
                        repaint_delay = Duration::MAX;
                        WindowFrame::Skipped
                    }
                    Ok(Acquired::Frame { .. }) => WindowFrame::Presented,
                    // The window's failure is not the session's: the guest goes back into the host.
                    Err(e) => {
                        log::warn!("the window failed, docking: {e}");
                        self.dock();
                        WindowFrame::Failed(e.to_string())
                    }
                });
                Ok(())
            }
            Target::Panel(index) => self.draw(guest, Surface::Panel, index, shapes, output.pixels_per_point, clear, camera),
            Target::Nothing | Target::Parts => Ok(()),
        };
        if drawn.is_ok() && matches!(target, Target::Panel(_) | Target::Parts) {
            // A part without a free texture keeps its last frame on show this time.
            for part in &mut parts {
                let Some(role) = part.role else { continue };
                let surface = Surface::Part(role);
                let pixels_per_point = part.output.pixels_per_point;
                let shapes = std::mem::take(&mut part.output.shapes);
                // Its menus and tooltips, on the physical pixel grid, inside its room.
                let room = guest.room_of(role).map(|[x, y, w, h]| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
                let popups =
                    part.popups.zip(room).map(|(rect, room)| on_pixels(rect.intersect(room), pixels_per_point)).filter(|rect| rect.is_positive());
                if let Err(e) = guest.show_popups(role, popups.map(|r| [r.min.x, r.min.y, r.width(), r.height()])) {
                    log::warn!("could not show the popups of part {role:?}: {e}");
                }
                if let Some(rect) = popups
                    && let Some(index) = guest.acquire_on(Surface::Popups(role))
                {
                    // The whole pass again, moved so the popups' corner is the texture's: what lies
                    // under them in the part is drawn too, the same as the part shows it.
                    let moved = shapes.iter().cloned().map(|mut clipped| {
                        clipped.shape.translate(-rect.min.to_vec2());
                        clipped.clip_rect = clipped.clip_rect.translate(-rect.min.to_vec2());
                        clipped
                    });
                    if let Err(e) = self.draw(guest, Surface::Popups(role), index, moved.collect(), pixels_per_point, [0.0; 4], camera) {
                        log::warn!("could not draw the popups of part {role:?}: {e}");
                    }
                }
                // The 3D layer goes over the host's view: what it does not draw is transparent.
                let clear = if role == Role::Layer3d { [0.0; 4] } else { clear };
                if let Some(index) = guest.acquire_on(surface)
                    && let Err(e) = self.draw(guest, surface, index, shapes, pixels_per_point, clear, camera)
                {
                    log::warn!("could not draw part {role:?}: {e}");
                }
            }
        }
        let mut renderer = self.renderer.write();
        for id in freed {
            renderer.free_texture(&id);
        }
        drop(renderer);
        drawn?;
        Ok(FrameOutput { repaint_delay, commands, copied, window })
    }

    /// The input of each part the host placed on its own, laid out in its room.
    fn parts_input(&mut self, guest: &Guest) -> Vec<(Role, egui::Vec2, egui::RawInput)> {
        guest
            .placed_parts()
            .into_iter()
            .filter_map(|role| {
                let surface = Surface::Part(role);
                let size = guest.size_of(surface)?;
                let mut input = self.input_for(guest, surface, crate::surfaces::viewport_id(role), size);
                let part = input.screen_rect.map_or(egui::Vec2::ZERO, |rect| rect.size());
                // Laid out in its room, so its menus and tooltips have the host's window to go to.
                if let Some([x, y, w, h]) = guest.room_of(role) {
                    input.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
                }
                Some((role, part, input))
            })
            .collect()
    }

    /// The input of one pass of `surface`, drawn as `viewport` at `size` (physical pixels and
    /// pixels per point): the host's input for it, and, as far as the app can tell, a visible
    /// window that has the keyboard while the guest does.
    fn input_for(&mut self, guest: &Guest, surface: Surface, viewport: egui::ViewportId, size: (u32, u32, f32)) -> egui::RawInput {
        let (width, height, pixels_per_point) = size;
        let pixels_per_point = pixels_per_point.max(0.1);
        let size_points = egui::vec2(width as f32 / pixels_per_point, height as f32 / pixels_per_point);
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.events).into_iter().partition(|(of, _)| *of == surface);
        self.events = rest;
        let mut input = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size_points)),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: mine.into_iter().map(|(_, event)| event).collect(),
            focused: self.focused,
            max_texture_side: Some(guest.device.limits().max_texture_dimension_2d as usize),
            ..Default::default()
        };
        let info = input.viewports.entry(viewport).or_default();
        info.native_pixels_per_point = Some(pixels_per_point);
        info.minimized = Some(false);
        info.occluded = Some(false);
        info.focused = Some(self.focused);
        input
    }

    /// Draw `shapes` into texture `index` of `surface` and hand it to the host; a 3D layer's frame
    /// names `camera`, the camera it was drawn from.
    #[allow(clippy::too_many_arguments, reason = "one frame's surface, target, shapes, scale, clear and camera")]
    fn draw(
        &mut self,
        guest: &mut Guest,
        surface: Surface,
        index: usize,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
        clear: [f32; 4],
        camera: u32,
    ) -> Result<()> {
        let Some(texture_size) = guest.texture_size_of(surface) else { return Ok(()) };
        let Some((width, height, _)) = guest.size_of(surface) else { return Ok(()) };
        self.ensure_targets(guest, surface, texture_size);
        let Some(shared) = guest.view_on(surface, index) else { return Ok(()) };
        let submission = self.render(guest, self.targets.get(&surface), shared, shapes, pixels_per_point, [width, height], clear);
        match surface {
            Surface::Part(Role::Layer3d) => guest.present_layer(index, submission, camera),
            _ => guest.present_on(surface, index, submission),
        }
    }

    /// Draw `shapes` into the window and show them. Returns what the window gave to draw into, its
    /// texture spent: a frame, or why there was none.
    fn draw_window(
        &mut self,
        guest: &Guest,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
        clear: [f32; 4],
    ) -> Result<Acquired<()>> {
        let (frame, size) = match self.window.acquire(&gpu(guest))? {
            Acquired::Frame { frame, size } => (frame, size),
            Acquired::Skipped => return Ok(Acquired::Skipped),
            Acquired::Again => return Ok(Acquired::Again),
        };
        if self.window_targets.as_ref().is_none_or(|targets| targets.size != (size[0], size[1])) {
            self.window_targets = Some(Targets::new(&guest.device, &self.options, (size[0], size[1])));
        }
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.render(guest, self.window_targets.as_ref(), &view, shapes, pixels_per_point, size, clear);
        self.window.present(&guest.queue, frame);
        Ok(Acquired::Frame { frame: (), size })
    }

    /// Encode and submit one pass of `shapes` ending in `output` (`size` pixels of it), through
    /// `targets`' MSAA and depth attachments when the app draws with them.
    #[allow(clippy::too_many_arguments, reason = "one pass's targets, output, shapes, scale, size and clear")]
    fn render(
        &self,
        guest: &Guest,
        targets: Option<&Targets>,
        output: &wgpu::TextureView,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
        size: [u32; 2],
        clear: [f32; 4],
    ) -> wgpu::SubmissionIndex {
        let primitives = self.ctx.tessellate(shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: size, pixels_per_point };
        let mut renderer = self.renderer.write();
        let mut encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft-dock guest frame") });
        let callbacks = renderer.update_buffers(&guest.device, &guest.queue, &mut encoder, &primitives, &screen);
        {
            let (view, resolve_target) = match targets.and_then(|targets| targets.msaa.as_ref()) {
                Some(msaa) => (msaa, Some(output)),
                None => (output, None),
            };
            let clear = wgpu::Color { r: f64::from(clear[0]), g: f64::from(clear[1]), b: f64::from(clear[2]), a: f64::from(clear[3]) };
            // A multisampled image is only needed until it is resolved.
            let store = if resolve_target.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store };
            let depth_stencil_attachment = targets.and_then(|targets| targets.depth.as_ref()).map(|depth| {
                let format = self.options.depth_stencil_format;
                wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: format
                        .is_some_and(|format| format.has_stencil_aspect())
                        .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
                }
            });
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("craft-dock guest ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store },
                })],
                depth_stencil_attachment,
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
        }
        guest.queue.submit(callbacks.into_iter().chain(std::iter::once(encoder.finish())))
    }

    /// Make `surface`'s MSAA and depth targets match its textures (they change on a large resize).
    fn ensure_targets(&mut self, guest: &Guest, of: Surface, size: (u32, u32)) {
        if self.targets.get(&of).is_some_and(|targets| targets.size == size) {
            return;
        }
        self.targets.insert(of, Targets::new(&guest.device, &self.options, size));
    }
}

impl Targets {
    /// The attachments the renderer `options` need at `size` beside the colour target.
    fn new(device: &wgpu::Device, options: &egui_wgpu::RendererOptions, size: (u32, u32)) -> Self {
        let samples = options.msaa_samples.max(1);
        let target = |label: &'static str, format: wgpu::TextureFormat| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let msaa = (samples > 1).then(|| target("craft-dock guest msaa", surface::FORMAT));
        let depth = options.depth_stencil_format.map(|format| target("craft-dock guest depth", format));
        Self { size, msaa, depth }
    }
}

/// The guest's GPU objects, which its window draws with too.
fn gpu(guest: &Guest) -> Gpu<'_> {
    Gpu { instance: &guest.instance, adapter: &guest.adapter, device: &guest.device }
}

/// `rect` grown to whole physical pixels at `pixels_per_point`, so what is drawn there lands on the
/// same pixels in its own texture as in the window.
fn on_pixels(rect: egui::Rect, pixels_per_point: f32) -> egui::Rect {
    let k = pixels_per_point.max(0.1);
    egui::Rect::from_min_max(
        egui::pos2((rect.min.x * k).floor() / k, (rect.min.y * k).floor() / k),
        egui::pos2((rect.max.x * k).ceil() / k, (rect.max.y * k).ceil() / k),
    )
}

// ---------------------------------------------------------------------------------------------
// Host side
// ---------------------------------------------------------------------------------------------

/// Shows one of a guest's surfaces in the host's interface: its panel (the default), or a part the
/// host placed on its own ([`GuestPanel::part`]).
#[derive(Default)]
pub struct GuestPanel {
    surface: Surface,
    /// egui texture ids for the guest textures we have shown, by their key ([`crate::host::Frame::key`]).
    registered: HashMap<u64, egui::TextureId>,
    /// The same for the part's popups (feature `popups`), which have textures of their own.
    popups: HashMap<u64, egui::TextureId>,
    focused: bool,
    hovered_last_frame: bool,
}

impl GuestPanel {
    /// Shows part `role` of the guest, which [`GuestPanel::show`] places at the rectangle it fills
    /// (feature `surfaces`); the guest then draws it there instead of inside its panel.
    pub fn part(role: Role) -> Self {
        Self { surface: Surface::Part(role), ..Self::default() }
    }

    /// Lay the guest's `Layer3d` part over `rect` of the host's own 3D view (feature `layer3d`): it
    /// is placed at that size, drawn when the guest has a frame, and takes no input, which stays
    /// the host's view's. Call every frame the view is shown, after [`Host::poll`] and after the
    /// host drew its view into `rect`.
    pub fn show_layer(&mut self, ui: &egui::Ui, host: &mut Host, render_state: &egui_wgpu::RenderState, rect: egui::Rect) {
        self.place_layer(ui, host, rect);
        self.paint_layer(ui, host, render_state, rect);
    }

    /// The first half of [`GuestPanel::show_layer`]: place the layer at `rect` and grant the guest
    /// its frame. A host that waits for the frame drawn from its camera
    /// ([`Host::wait_for_frame`]) does so between this and [`GuestPanel::paint_layer`].
    pub fn place_layer(&mut self, ui: &egui::Ui, host: &mut Host, rect: egui::Rect) {
        // A layer takes no input, so it opens no menu: it needs no room around it.
        self.track_size(ui.ctx(), host, rect, false);
        host.begin_frame();
    }

    /// The second half of [`GuestPanel::show_layer`]: paint the newest layer frame over `rect`.
    pub fn paint_layer(&mut self, ui: &egui::Ui, host: &Host, render_state: &egui_wgpu::RenderState, rect: egui::Rect) {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let Some(frame) = host.frame_of(self.surface) else { return };
        let id = registered(&mut self.registered, render_state, host, frame);
        let shown = egui::Rect::from_min_size(rect.min, egui::vec2(frame.width as f32, frame.height as f32) / pixels_per_point);
        ui.painter_at(rect).image(id, shown, filled(frame), egui::Color32::WHITE);
    }

    /// Keep the guest's surface placed at the rest of `ui` and grant its frame, drawing nothing and
    /// taking no input: for a host that shows its own view there until the guest has drawn a frame
    /// since its panel was shown again ([`Host::panel_current`]). Returns the rectangle.
    pub fn place(&mut self, ui: &egui::Ui, host: &mut Host) -> egui::Rect {
        let rect = ui.available_rect_before_wrap();
        self.track_size(ui.ctx(), host, rect, true);
        if ui.ctx().input(|input| input.viewport().visible()) != Some(false) {
            host.begin_frame();
        }
        rect
    }

    /// Fill the rest of `ui` with the guest's surface. Call every frame, after [`Host::poll`].
    pub fn show(&mut self, ui: &mut egui::Ui, host: &mut Host, render_state: &egui_wgpu::RenderState) -> egui::Response {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let pixels_per_point = ui.ctx().pixels_per_point();

        self.track_size(ui.ctx(), host, rect, true);
        // A minimized or covered window is not painted (eframe still runs the app's passes, as
        // fast as they are asked for), so the guest has nothing to draw for.
        if ui.ctx().input(|input| input.viewport().visible()) != Some(false) {
            host.begin_frame();
        }

        match host.frame_of(self.surface) {
            Some(frame) => {
                let id = registered(&mut self.registered, render_state, host, frame);
                // Only the part of the texture the frame fills, at one texture pixel per screen
                // pixel: never stretched. Until the guest has drawn at a new panel size, the
                // last frame shows at its own size and the background fills the rest.
                let uv = filled(frame);
                let shown = egui::Rect::from_min_size(rect.min, egui::vec2(frame.width as f32, frame.height as f32) / pixels_per_point);
                let painter = ui.painter_at(rect);
                if !rect.size().eq(&shown.size()) {
                    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
                }
                painter.image(id, shown, uv, egui::Color32::WHITE);
            }
            // A part shows nothing until its first frame; the panel says it is starting.
            None if self.surface != Surface::Panel => {}
            None => {
                ui.painter().rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Starting…",
                    egui::FontId::proportional(16.0),
                    ui.visuals().weak_text_color(),
                );
            }
        }

        let popups = match self.surface {
            Surface::Part(role) => self.show_popups(ui.ctx(), host, render_state, rect, role),
            Surface::Panel | Surface::Popups(_) => None,
        };
        self.forward_input(ui, host, rect, &response, popups.as_ref());
        response
    }

    /// Tell the guest the surface's size as soon as it changes (a part's first size places it). A
    /// resize inside the guest's textures costs the guest nothing but the redraw, so there is no
    /// reason to wait.
    /// A part that takes input gets the host's window as its `room`: its menus and tooltips may go
    /// anywhere in it.
    fn track_size(&self, ctx: &egui::Context, host: &mut Host, rect: egui::Rect, room: bool) {
        let pixels_per_point = ctx.pixels_per_point();
        let wanted = (((rect.width() * pixels_per_point).round() as u32).max(1), ((rect.height() * pixels_per_point).round() as u32).max(1));
        match self.surface {
            Surface::Panel => host.resize(wanted.0, wanted.1, pixels_per_point),
            Surface::Part(role) => {
                let window = ctx.content_rect();
                let room = room.then(|| [window.left() - rect.left(), window.top() - rect.top(), window.width(), window.height()]);
                host.place_part_in(role, wanted.0, wanted.1, pixels_per_point, room);
            }
            Surface::Popups(_) => {}
        }
    }

    /// Show part `role`'s open menus and tooltips over everything else in the host's window, where
    /// the guest laid them out around the part at `rect` (feature `popups`). Returns their response,
    /// which takes the pointer over them.
    fn show_popups(
        &mut self,
        ctx: &egui::Context,
        host: &Host,
        render_state: &egui_wgpu::RenderState,
        rect: egui::Rect,
        role: Role,
    ) -> Option<egui::Response> {
        let ([x, y, w, h], frame) = host.popups_of(role)?;
        let at = egui::Rect::from_min_size(rect.min + egui::vec2(x, y), egui::vec2(w, h));
        let id = registered(&mut self.popups, render_state, host, frame);
        let shown = egui::Rect::from_min_size(at.min, egui::vec2(frame.width as f32, frame.height as f32) / ctx.pixels_per_point());
        let uv = filled(frame);
        let area = egui::Area::new(egui::Id::unique("craft_dock::popups").with(role))
            .order(egui::Order::Foreground)
            .fixed_pos(at.min)
            .constrain(false)
            .show(ctx, |ui| {
                let response = ui.allocate_rect(at, egui::Sense::click_and_drag());
                ui.painter().image(id, shown, uv, egui::Color32::WHITE);
                response
            });
        Some(area.inner)
    }

    /// Forward the host's input over the surface at `rect` (and over its `popups`) to the guest, in
    /// the surface's points. While a part's popups are open every click goes to it, so a click
    /// elsewhere closes them as it would in the guest's own window.
    fn forward_input(&mut self, ui: &egui::Ui, host: &mut Host, rect: egui::Rect, response: &egui::Response, popups: Option<&egui::Response>) {
        let over = response.hovered() || response.dragged() || popups.is_some_and(|popups| popups.hovered() || popups.dragged());
        let clicks = over || popups.is_some();
        if response.clicked() || response.drag_started() {
            self.focused = true;
        } else if !over && ui.input(|input| input.pointer.any_pressed()) {
            self.focused = false;
        }

        let origin = rect.min.to_vec2();
        let focused = self.focused;
        let mut events = Vec::new();
        ui.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::PointerMoved(position) if over => events.push(egui::Event::PointerMoved(*position - origin)),
                    egui::Event::PointerButton { .. } if clicks => {
                        let mut event = event.clone();
                        if let egui::Event::PointerButton { pos, .. } = &mut event {
                            *pos -= origin;
                        }
                        events.push(event);
                    }
                    egui::Event::MouseWheel { .. } | egui::Event::Zoom(_) if over => events.push(event.clone()),
                    egui::Event::ModifiersChanged(_) => events.push(event.clone()),
                    // A key the host keeps for itself is the host's, pressed and released.
                    egui::Event::Key { key, modifiers, .. } if host.keeps(*key, *modifiers) => {}
                    egui::Event::Text(_) | egui::Event::Key { .. } | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) if focused => {
                        events.push(event.clone());
                    }
                    _ => {}
                }
            }
        });
        if self.hovered_last_frame && !over {
            events.push(egui::Event::PointerGone);
        }
        self.hovered_last_frame = over;

        if events.is_empty() {
            host.set_focused(self.surface, focused);
        } else {
            host.send_input_to(self.surface, events, focused);
        }
    }

    /// Forget everything about the guest that was shown (after it exits or is replaced).
    pub fn reset(&mut self, render_state: &egui_wgpu::RenderState) {
        let mut renderer = render_state.renderer.write();
        for (_, id) in self.registered.drain().chain(self.popups.drain()) {
            renderer.free_texture(&id);
        }
        *self = Self { surface: self.surface, ..Self::default() };
    }
}

/// The part of a frame's texture the frame fills, as texture coordinates.
fn filled(frame: &crate::host::Frame) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::Pos2::ZERO,
        egui::pos2(frame.width as f32 / frame.texture_width as f32, frame.height as f32 / frame.texture_height as f32),
    )
}

/// The egui texture for `frame`'s guest texture, registered with the host's renderer on first use;
/// then the registrations of textures the guest has removed are freed from `known`.
fn registered(
    known: &mut HashMap<u64, egui::TextureId>,
    render_state: &egui_wgpu::RenderState,
    host: &Host,
    frame: &crate::host::Frame,
) -> egui::TextureId {
    if let Some(id) = known.get(&frame.key) {
        return *id;
    }
    let mut renderer = render_state.renderer.write();
    known.retain(|key, id| {
        let alive = host.holds_texture(*key);
        if !alive {
            renderer.free_texture(id);
        }
        alive
    });
    let id = renderer.register_native_texture(&render_state.device, &frame.view, wgpu::FilterMode::Linear);
    known.insert(frame.key, id);
    id
}
