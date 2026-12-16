//! The guest's surfaces in the host's interface in the browser: [`GuestPanel`] places the guest's
//! page, in its `iframe`, over the rectangles the panel and the placed parts take, clipped to them
//! less the host's own layers above each (cards, menus, dialogs, tooltips), which the host draws
//! in its canvas below the page. The browser shows the page as it draws and gives it its input.
//! The desktop's panel shows the guest's frames instead (`panel.rs`); the calls are the same.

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
        self.place_at(ui, host, rect);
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
        self.place_at(ui, host, rect);
        if self.surface == Surface::Panel {
            host.veil(true);
        }
        rect
    }

    fn place_at(&mut self, ui: &egui::Ui, host: &mut Host, rect: egui::Rect) {
        let ctx = ui.ctx();
        // A point is `zoom_factor` CSS pixels: eframe's web runner takes the device's pixel ratio
        // as the native scale.
        let css = ctx.zoom_factor();
        let page = |r: egui::Rect| [r.left() * css, r.top() * css, r.width() * css, r.height() * css];
        match self.surface {
            Surface::Panel => {
                // The panel is the host's view: every layer of the host's is above it.
                let (mut holes, modal) = above(ctx, None, rect);
                holes.extend(self.covered_by.iter().copied().filter(|r| r.intersects(rect)));
                let holes: Vec<[f32; 4]> = holes.into_iter().map(page).collect();
                host.place(page(rect), &holes, modal, ctx.pixels_per_point() / css, ctx.global_style().visuals.dark_mode);
            }
            Surface::Part(role) => {
                let (holes, _) = above(ctx, Some(ui.layer_id()), rect);
                let holes: Vec<[f32; 4]> = holes.into_iter().map(page).collect();
                host.place_part(role, page(rect), &holes);
            }
            Surface::Popups(_) => {}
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
        self.covered_by.clear();
    }
}

/// This page's areas drawn above `layer` (the host's view when `None`) that meet `over` (cards,
/// popups, menus, tooltips, windows), from the last frame, in a stable order; and whether a modal
/// is open.
fn above(ctx: &egui::Context, layer: Option<egui::LayerId>, over: egui::Rect) -> (Vec<egui::Rect>, bool) {
    ctx.memory(|memory| {
        let order: Vec<egui::LayerId> = memory.layer_ids().collect();
        // Back to front: by order, then as the areas were last raised.
        let rank = |layer: &egui::LayerId| (layer.order, order.iter().position(|placed| placed == layer));
        let mine = layer.map(|layer| rank(&layer));
        let mut rects: Vec<egui::Rect> = memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|other| match mine {
                Some(mine) => rank(other) > mine,
                None => other.order > egui::Order::Background,
            })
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
