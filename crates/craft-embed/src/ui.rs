//! egui glue for both roles.
//!
//! - [`OffscreenUi`] (guest): runs an egui interface with no window, drawing each frame into one
//!   of the guest's shared textures. The interface code is the same closure the app would hand
//!   to a window.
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
}

impl OffscreenUi {
    /// An egui interface drawn at one sample with no depth buffer.
    pub fn new(guest: &Guest) -> Self {
        Self::with_options(guest, egui_wgpu::RendererOptions::default())
    }

    /// An egui interface drawn as a window with these renderer options would be: the same MSAA
    /// sample count and depth format, which an app's paint callbacks build their pipelines for.
    pub fn with_options(guest: &Guest, options: egui_wgpu::RendererOptions) -> Self {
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
        }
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
        self.events.extend(events.into_iter().map(|event| (surface, event)));
        self.focused = focused;
    }

    /// Run the interface once and draw it into pool texture `index`, then hand that texture to
    /// the host; with no texture, run it without drawing (a last pass before leaving). Returns how
    /// soon egui wants to be run again (animations ask for "at once").
    pub fn frame(&mut self, guest: &mut Guest, index: Option<usize>, mut add_ui: impl FnMut(&mut egui::Ui)) -> Result<Duration> {
        let output = self.frame_with(guest, index, [0.0, 0.0, 0.0, 1.0], |ctx, input| ctx.run_ui(input, |ui| add_ui(ui)))?;
        Ok(output.repaint_delay)
    }

    /// [`OffscreenUi::frame`] for a caller that runs the pass itself: `run` gets the context and
    /// this frame's input and returns egui's output (an eframe app's `raw_input_hook`, `logic` and
    /// `ui` all go there). The frame is cleared to `clear` (linear RGBA, as `App::clear_color`).
    /// With no `index` the pass runs and egui's texture changes are applied, but nothing is drawn
    /// or handed to the host.
    ///
    /// The parts the host placed on their own (feature `surfaces`) are drawn in the same pass, as
    /// the app shows them ([`crate::surfaces::show`]), each into a free texture of its own.
    pub fn frame_with(
        &mut self,
        guest: &mut Guest,
        index: Option<usize>,
        clear: [f32; 4],
        run: impl FnOnce(&egui::Context, egui::RawInput) -> egui::FullOutput,
    ) -> Result<FrameOutput> {
        self.frame_with_parts(guest, index, index.is_some(), clear, run)
    }

    /// [`OffscreenUi::frame_with`], drawing the panel only with an `index`, and the placed parts
    /// when `draw_parts`: a host that hides the panel (and shows only a part, such as a 3D layer
    /// over its own view) gets its parts without the guest drawing the panel it does not show.
    pub fn frame_with_parts(
        &mut self,
        guest: &mut Guest,
        index: Option<usize>,
        draw_parts: bool,
        clear: [f32; 4],
        run: impl FnOnce(&egui::Context, egui::RawInput) -> egui::FullOutput,
    ) -> Result<FrameOutput> {
        // The camera this pass draws the 3D layer from: a newer one may arrive while it runs.
        let camera = guest.camera();
        let (width, height, pixels_per_point) = guest.size();
        let input = self.input_for(guest, Surface::Panel, egui::ViewportId::ROOT, (width, height, pixels_per_point));
        let parts: Vec<(Role, egui::RawInput)> = guest
            .placed_parts()
            .into_iter()
            .filter_map(|role| {
                let surface = Surface::Part(role);
                let size = guest.size_of(surface)?;
                Some((role, self.input_for(guest, surface, crate::surfaces::viewport_id(role), size)))
            })
            .collect();
        crate::surfaces::begin_pass(&self.ctx, parts);
        let mut output = run(&self.ctx, input);
        let mut parts = crate::surfaces::end_pass(&self.ctx);

        let commands = output.viewport_output.remove(&egui::ViewportId::ROOT).map(|root| (root.repaint_delay, root.commands));
        let (mut repaint_delay, commands) = commands.unwrap_or((Duration::MAX, Vec::new()));
        for (role, part) in &parts {
            if let Some(viewport) = role.and_then(|role| part.viewport_output.get(&crate::surfaces::viewport_id(role))) {
                repaint_delay = repaint_delay.min(viewport.repaint_delay);
            }
        }
        let copied = std::iter::once(&output).chain(parts.iter().map(|(_, part)| part)).find_map(|output| {
            output.platform_output.commands.iter().find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
        });

        // Both lists of every pass must be drained: this egui's `TexturesDelta` asserts on drop
        // that nothing in it was left unapplied. Every texture is set before anything is drawn, and
        // freed after. The parts' passes ran inside the app's and ended first, so their changes are
        // the older ones: they go first, or a font atlas the app's pass rebuilt after them would
        // get their stale glyphs written over it.
        {
            let mut renderer = self.renderer.write();
            for delta in parts.iter_mut().map(|(_, part)| &mut part.textures_delta).chain(std::iter::once(&mut output.textures_delta)) {
                for (id, deltas) in delta.set.drain() {
                    for delta in deltas {
                        renderer.update_texture(&guest.device, &guest.queue, id, &delta);
                    }
                }
            }
        }
        let mut freed: Vec<egui::TextureId> = output.textures_delta.free.drain().collect();
        for (_, part) in &mut parts {
            freed.extend(part.textures_delta.free.drain());
        }

        let drawn = match index {
            Some(index) => {
                let shapes = std::mem::take(&mut output.shapes);
                self.draw(guest, Surface::Panel, index, shapes, output.pixels_per_point, clear, camera)
            }
            None => Ok(()),
        };
        if drawn.is_ok() && draw_parts {
            // A part without a free texture keeps its last frame on show this time.
            for (role, part) in &mut parts {
                let Some(role) = *role else { continue };
                let surface = Surface::Part(role);
                // The 3D layer goes over the host's view: what it does not draw is transparent.
                let clear = if role == Role::Layer3d { [0.0; 4] } else { clear };
                if let Some(index) = guest.acquire_on(surface) {
                    let shapes = std::mem::take(&mut part.shapes);
                    if let Err(e) = self.draw(guest, surface, index, shapes, part.pixels_per_point, clear, camera) {
                        log::warn!("could not draw part {role:?}: {e}");
                    }
                }
            }
        }
        let mut renderer = self.renderer.write();
        for id in freed {
            renderer.free_texture(&id);
        }
        drop(renderer);
        drawn?;
        Ok(FrameOutput { repaint_delay, commands, copied })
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
        let primitives = self.ctx.tessellate(shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point };
        let mut renderer = self.renderer.write();
        let mut encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft-embed guest frame") });
        let callbacks = renderer.update_buffers(&guest.device, &guest.queue, &mut encoder, &primitives, &screen);
        {
            let targets = self.targets.get(&surface);
            let Some(shared) = guest.view_on(surface, index) else { return Ok(()) };
            let (view, resolve_target) = match targets.and_then(|targets| targets.msaa.as_ref()) {
                Some(msaa) => (msaa, Some(shared)),
                None => (shared, None),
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
                label: Some("craft-embed guest ui"),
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
        let submission = guest.queue.submit(callbacks.into_iter().chain(std::iter::once(encoder.finish())));
        drop(renderer);
        match surface {
            Surface::Part(Role::Layer3d) => guest.present_layer(index, submission, camera),
            _ => guest.present_on(surface, index, submission),
        }
    }

    /// Make `surface`'s MSAA and depth targets match its textures (they change on a large resize).
    fn ensure_targets(&mut self, guest: &Guest, of: Surface, size: (u32, u32)) {
        if self.targets.get(&of).is_some_and(|targets| targets.size == size) {
            return;
        }
        let samples = self.options.msaa_samples.max(1);
        let target = |label: &'static str, format: wgpu::TextureFormat| {
            guest
                .device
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
        let msaa = (samples > 1).then(|| target("craft-embed guest msaa", surface::FORMAT));
        let depth = self.options.depth_stencil_format.map(|format| target("craft-embed guest depth", format));
        self.targets.insert(of, Targets { size, msaa, depth });
    }
}

// ---------------------------------------------------------------------------------------------
// Host side
// ---------------------------------------------------------------------------------------------

/// Shows one of a guest's surfaces in the host's interface: its panel (the default), or a part the
/// host placed on its own ([`GuestPanel::part`]).
#[derive(Default)]
pub struct GuestPanel {
    surface: Surface,
    /// egui texture ids for the guest textures we have shown, for one pool generation.
    registered: HashMap<(u32, u32), egui::TextureId>,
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
        self.track_size(host, rect, ui.ctx().pixels_per_point());
        host.begin_frame();
    }

    /// The second half of [`GuestPanel::show_layer`]: paint the newest layer frame over `rect`.
    pub fn paint_layer(&mut self, ui: &egui::Ui, host: &Host, render_state: &egui_wgpu::RenderState, rect: egui::Rect) {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let Some(frame) = host.frame_of(self.surface) else { return };
        let id = self.texture_id(render_state, frame.key, &frame.view);
        let uv = egui::Rect::from_min_max(
            egui::Pos2::ZERO,
            egui::pos2(frame.width as f32 / frame.texture_width as f32, frame.height as f32 / frame.texture_height as f32),
        );
        let shown = egui::Rect::from_min_size(rect.min, egui::vec2(frame.width as f32, frame.height as f32) / pixels_per_point);
        ui.painter_at(rect).image(id, shown, uv, egui::Color32::WHITE);
    }

    /// Fill the rest of `ui` with the guest's surface. Call every frame, after [`Host::poll`].
    pub fn show(&mut self, ui: &mut egui::Ui, host: &mut Host, render_state: &egui_wgpu::RenderState) -> egui::Response {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let pixels_per_point = ui.ctx().pixels_per_point();

        self.track_size(host, rect, pixels_per_point);
        // A minimized or covered window is not painted (eframe still runs the app's passes, as
        // fast as they are asked for), so the guest has nothing to draw for.
        if ui.ctx().input(|input| input.viewport().visible()) != Some(false) {
            host.begin_frame();
        }

        match host.frame_of(self.surface) {
            Some(frame) => {
                let id = self.texture_id(render_state, frame.key, &frame.view);
                // Only the part of the texture the frame fills, at one texture pixel per screen
                // pixel: never stretched. Until the guest has drawn at a new panel size, the
                // last frame shows at its own size and the background fills the rest.
                let uv = egui::Rect::from_min_max(
                    egui::Pos2::ZERO,
                    egui::pos2(frame.width as f32 / frame.texture_width as f32, frame.height as f32 / frame.texture_height as f32),
                );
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

        self.forward_input(ui, host, rect, &response);
        response
    }

    /// Tell the guest the surface's size as soon as it changes (a part's first size places it). A
    /// resize inside the guest's textures costs the guest nothing but the redraw, so there is no
    /// reason to wait.
    fn track_size(&self, host: &mut Host, rect: egui::Rect, pixels_per_point: f32) {
        let wanted = (((rect.width() * pixels_per_point).round() as u32).max(1), ((rect.height() * pixels_per_point).round() as u32).max(1));
        match self.surface {
            Surface::Panel => host.resize(wanted.0, wanted.1, pixels_per_point),
            Surface::Part(role) => host.place_part(role, wanted.0, wanted.1, pixels_per_point),
        }
    }

    /// The egui texture for a guest texture, registered with the host's renderer on first use.
    fn texture_id(&mut self, render_state: &egui_wgpu::RenderState, key: (u32, u32), view: &wgpu::TextureView) -> egui::TextureId {
        if let Some(id) = self.registered.get(&key) {
            return *id;
        }
        let mut renderer = render_state.renderer.write();
        // A new generation means a new pool: forget the textures of the old one.
        if self.registered.keys().any(|(generation, _)| *generation != key.0) {
            for (_, id) in self.registered.drain() {
                renderer.free_texture(&id);
            }
        }
        let id = renderer.register_native_texture(&render_state.device, view, wgpu::FilterMode::Linear);
        self.registered.insert(key, id);
        id
    }

    fn forward_input(&mut self, ui: &egui::Ui, host: &mut Host, rect: egui::Rect, response: &egui::Response) {
        let over = response.hovered() || response.dragged();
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
                    egui::Event::PointerButton { .. } if over => {
                        let mut event = event.clone();
                        if let egui::Event::PointerButton { pos, .. } = &mut event {
                            *pos -= origin;
                        }
                        events.push(event);
                    }
                    egui::Event::MouseWheel { .. } | egui::Event::Zoom(_) if over => events.push(event.clone()),
                    egui::Event::ModifiersChanged(_) => events.push(event.clone()),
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

        if !events.is_empty() {
            host.send_input_to(self.surface, events, focused);
        }
    }

    /// Forget everything about the guest that was shown (after it exits or is replaced).
    pub fn reset(&mut self, render_state: &egui_wgpu::RenderState) {
        let mut renderer = render_state.renderer.write();
        for (_, id) in self.registered.drain() {
            renderer.free_texture(&id);
        }
        *self = Self { surface: self.surface, ..Self::default() };
    }
}
