//! The guest's surfaces in the host's interface in the browser: [`GuestPanel`] places the guest's
//! page, in its `iframe`, over the rectangle the panel takes, clipped around the host's own
//! overlays there (menus, dialogs, tooltips), which the host draws in its canvas below the page.
//! The browser shows the page as it draws and gives it its input. The desktop's panel shows the
//! guest's frames instead (`panel.rs`); the calls are the same.

use crate::host_session::HostEvent;
use crate::protocol::{Camera, Role, Surface};
use crate::session::web::host::Host;

/// Shows one of a guest's surfaces in the host's interface: its panel (the default), or a part the
/// host placed on its own ([`GuestPanel::part`]).
#[derive(Default)]
pub struct GuestPanel {
    surface: Surface,
    /// The host's controls over the panel, from the last [`GuestPanel::show`].
    covered_by: Vec<egui::Rect>,
    /// The holes and the modal flag last given to the page, so it is clipped only on a change.
    covered: (Vec<[f32; 4]>, bool),
}

impl GuestPanel {
    /// Shows part `role` of the guest, placed at the rectangle [`GuestPanel::show`] fills.
    pub fn part(role: Role) -> Self {
        Self { surface: Surface::Part(role), ..Self::default() }
    }

    /// Fill the rest of `ui` with the guest's surface: its page goes over that rectangle, clipped
    /// around `covered` (the host's own controls over it, drawn in its canvas below the page) and
    /// this page's overlays. Call every frame, after [`Host::poll`].
    pub fn show(&mut self, ui: &mut egui::Ui, host: &mut Host, _render_state: &egui_wgpu::RenderState, covered: &[egui::Rect]) -> egui::Response {
        let rect = ui.available_rect_before_wrap();
        // The page takes its own input; the host's canvas below it takes none there.
        let response = ui.allocate_rect(rect, egui::Sense::hover());
        self.covered_by = covered.to_vec();
        self.place_at(ui.ctx(), host, rect);
        if self.surface == Surface::Panel {
            host.veil(false);
        }
        response
    }

    /// Keep the guest's surface placed at the rest of `ui`, drawing there, but showing nothing and
    /// taking no input: for a host that shows the guest only once it has drawn
    /// ([`Host::is_ready`]). Returns the rectangle.
    pub fn place(&mut self, ui: &egui::Ui, host: &mut Host) -> egui::Rect {
        let rect = ui.available_rect_before_wrap();
        self.place_at(ui.ctx(), host, rect);
        if self.surface == Surface::Panel {
            host.veil(true);
        }
        rect
    }

    fn place_at(&mut self, ctx: &egui::Context, host: &mut Host, rect: egui::Rect) {
        if self.surface != Surface::Panel {
            // A page is one rectangle: its parts are not placed on their own yet.
            return;
        }
        // A point is `zoom_factor` CSS pixels: eframe's web runner takes the device's pixel ratio
        // as the native scale.
        let css = ctx.zoom_factor();
        let device = ctx.pixels_per_point() / css;
        let page = |r: egui::Rect| [r.left() * css, r.top() * css, r.width() * css, r.height() * css];
        host.place(page(rect), device, ctx.global_style().visuals.dark_mode);
        let (mut overlays, modal) = overlays(ctx, rect);
        overlays.extend(self.covered_by.iter().copied().filter(|r| r.intersects(rect)));
        let covered = (overlays.into_iter().map(page).collect::<Vec<_>>(), modal);
        if covered != self.covered {
            host.cover(&covered.0, covered.1);
            self.covered = covered;
        }
    }

    /// The 3D layer over the host's own view (feature `layer3d`): a page shares no depth with its
    /// host, so the web offers none (docs/docking-protocol.md, "On the web"), and this draws
    /// nothing.
    pub fn show_layer_from(
        &mut self,
        _ui: &egui::Ui,
        _host: &mut Host,
        _render_state: &egui_wgpu::RenderState,
        _rect: egui::Rect,
        _camera: Camera,
        _wait: std::time::Duration,
    ) -> Vec<HostEvent> {
        Vec::new()
    }

    /// Forget what was shown: the page goes with its host.
    pub fn reset(&mut self, _render_state: &egui_wgpu::RenderState) {
        self.covered = (Vec::new(), false);
    }
}

/// This page's areas drawn above its view that meet `over` (popups, menus, tooltips, windows), from
/// the last frame, in a stable order; and whether a modal is open.
fn overlays(ctx: &egui::Context, over: egui::Rect) -> (Vec<egui::Rect>, bool) {
    ctx.memory(|memory| {
        let mut rects: Vec<egui::Rect> = memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|layer| layer.order > egui::Order::Background)
            .filter_map(|layer| memory.area_rect(layer.id))
            .filter(|r| r.is_positive() && r.intersects(over))
            .collect();
        rects.sort_by(|a, b| {
            (a.min.x, a.min.y, a.max.x, a.max.y).partial_cmp(&(b.min.x, b.min.y, b.max.x, b.max.y)).unwrap_or(std::cmp::Ordering::Equal)
        });
        rects.dedup();
        (rects, memory.top_modal_layer().is_some())
    })
}
