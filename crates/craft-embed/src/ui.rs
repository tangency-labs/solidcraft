//! egui glue for both roles.
//!
//! - [`OffscreenUi`] (guest): runs an egui interface with no window, drawing each frame into one
//!   of the guest's shared textures. The interface code is the same closure the app would hand
//!   to a window.
//! - [`GuestPanel`] (host): shows a guest's latest frame in a rectangle of the host's interface
//!   and forwards the pointer and keyboard to it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui_wgpu::wgpu;

use crate::Result;
use crate::guest::Guest;
use crate::host::Host;
use crate::surface;

// ---------------------------------------------------------------------------------------------
// Guest side
// ---------------------------------------------------------------------------------------------

pub struct OffscreenUi {
    pub ctx: egui::Context,
    renderer: egui_wgpu::Renderer,
    started: Instant,
    events: Vec<egui::Event>,
    focused: bool,
}

impl OffscreenUi {
    pub fn new(guest: &Guest) -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(if guest.dark_mode { egui::Theme::Dark } else { egui::Theme::Light });
        let renderer = egui_wgpu::Renderer::new(&guest.device, surface::FORMAT, egui_wgpu::RendererOptions::default());
        Self { ctx, renderer, started: Instant::now(), events: Vec::new(), focused: false }
    }

    /// Queue input the host forwarded; it is consumed by the next [`OffscreenUi::frame`].
    pub fn push_input(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.events.extend(events);
        self.focused = focused;
    }

    /// Run the interface once and draw it into pool texture `index`, then hand that texture to
    /// the host. Returns how soon egui wants to be run again (animations ask for "at once").
    pub fn frame(&mut self, guest: &mut Guest, index: usize, add_ui: impl FnMut(&mut egui::Ui)) -> Result<Duration> {
        let pixels_per_point = guest.pixels_per_point.max(0.1);
        let size_points = egui::vec2(guest.width as f32 / pixels_per_point, guest.height as f32 / pixels_per_point);

        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size_points)),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.events),
            focused: self.focused,
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(pixels_per_point);

        let mut output = self.ctx.run_ui(input, add_ui);

        // Both lists must be drained: this egui's `TexturesDelta` asserts on drop that nothing
        // in it was left unapplied.
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in deltas {
                self.renderer.update_texture(&guest.device, &guest.queue, id, &delta);
            }
        }
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [guest.width, guest.height], pixels_per_point: output.pixels_per_point };

        let mut encoder = guest.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft-embed guest frame") });
        let callbacks = self.renderer.update_buffers(&guest.device, &guest.queue, &mut encoder, &primitives, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("craft-embed guest ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: guest.view(index),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            self.renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
        }
        guest.queue.submit(callbacks.into_iter().chain(std::iter::once(encoder.finish())));

        for id in output.textures_delta.free.drain() {
            self.renderer.free_texture(&id);
        }

        guest.present(index)?;

        let delay = output.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |viewport| viewport.repaint_delay);
        Ok(delay)
    }
}

// ---------------------------------------------------------------------------------------------
// Host side
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct GuestPanel {
    /// egui texture ids for the guest textures we have shown, for one pool generation.
    registered: HashMap<(u32, u32), egui::TextureId>,
    focused: bool,
    hovered_last_frame: bool,
}

impl GuestPanel {
    /// Fill the rest of `ui` with the guest. Call every frame, after [`Host::poll`].
    pub fn show(&mut self, ui: &mut egui::Ui, host: &mut Host, render_state: &egui_wgpu::RenderState) -> egui::Response {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let pixels_per_point = ui.ctx().pixels_per_point();

        Self::track_size(host, rect, pixels_per_point);
        // A minimized or covered window is not painted (eframe still runs the app's passes, as
        // fast as they are asked for), so the guest has nothing to draw for.
        if ui.ctx().input(|input| input.viewport().visible()) != Some(false) {
            host.begin_frame();
        }

        match host.frame() {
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

    /// Tell the guest the panel's size as soon as it changes. A resize inside the guest's
    /// textures costs the guest nothing but the redraw, so there is no reason to wait.
    fn track_size(host: &mut Host, rect: egui::Rect, pixels_per_point: f32) {
        let wanted = (((rect.width() * pixels_per_point).round() as u32).max(1), ((rect.height() * pixels_per_point).round() as u32).max(1));
        host.resize(wanted.0, wanted.1, pixels_per_point);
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
            host.send_input(events, focused);
        }
    }

    /// Forget everything about the guest that was shown (after it exits or is replaced).
    pub fn reset(&mut self, render_state: &egui_wgpu::RenderState) {
        let mut renderer = render_state.renderer.write();
        for (_, id) in self.registered.drain() {
            renderer.free_texture(&id);
        }
        *self = Self::default();
    }
}
