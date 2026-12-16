//! The guest's surfaces in the host's interface on the desktop: [`GuestPanel`] shows a guest's
//! latest frame in a rectangle of the host's interface and forwards the pointer and keyboard to it.
//! In the browser the same panel places the guest's page there instead (`panel_web.rs`).

use std::collections::HashMap;

use egui_wgpu::wgpu;

use crate::host::Host;
use crate::protocol::{Role, Surface};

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

    /// The 3D layer drawn from the host's `camera` over `rect` of its own view, lock-step: when the
    /// camera moved, wait up to `wait` for the layer drawn from it, so the guest's scene and the
    /// host's are drawn from one camera; a slow guest shows its newest layer after the wait.
    /// Returns what the guest said meanwhile, for the caller to handle as [`Host::poll`]'s.
    pub fn show_layer_from(
        &mut self,
        ui: &egui::Ui,
        host: &mut Host,
        render_state: &egui_wgpu::RenderState,
        rect: egui::Rect,
        camera: crate::protocol::Camera,
        wait: std::time::Duration,
    ) -> Vec<crate::host_session::HostEvent> {
        let moved = host.set_camera(camera);
        self.place_layer(ui, host, rect);
        let events = match moved {
            Some(serial) => host.wait_for_frame(Surface::Part(Role::Layer3d), serial, wait),
            None => Vec::new(),
        };
        self.paint_layer(ui, host, render_state, rect);
        events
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
    /// `covered`: the host's own controls over it, which it paints over the guest's frame.
    pub fn show(&mut self, ui: &mut egui::Ui, host: &mut Host, render_state: &egui_wgpu::RenderState, _covered: &[egui::Rect]) -> egui::Response {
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
            Surface::Panel => host.session().resize(wanted.0, wanted.1, pixels_per_point),
            Surface::Part(role) => {
                let window = ctx.content_rect();
                let room = room.then(|| [window.left() - rect.left(), window.top() - rect.top(), window.width(), window.height()]);
                host.place_part(role, wanted.0, wanted.1, pixels_per_point, room);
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
