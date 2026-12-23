//! Quick sizes for the native History window. The actual window shape still
//! selects the view, including after a manual resize.
use solidcraft_engine::panels::{Flow, InstanceId, Size, Zone, responsive};
use solidcraft_theme::Tokens;

use super::{DesktopNativeAdapter, NativePlacement, native_window_chrome, production};
use crate::ui_kit::{HostChrome, panel_host_control};

pub(super) fn constrain(ctx: &egui::Context, min: &mut Size, max: Size) {
    // Keep room for two controls even at the narrowest column width.
    let width = 2.0 * Tokens::get().form_close_size + ctx.global_style().spacing.item_spacing.x;
    min.width = min.width.max(width).min(max.width);
    min.height = min.height.max(native_window_chrome(ctx, true) + production::strip_height()).min(max.height);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Strip,
    Grid,
    Column,
    List,
}

impl View {
    fn current(size: Size) -> Self {
        match responsive(Zone::Window, size, None) {
            Ok((Flow::Wide, _)) if production::tall_height(size.height) => Self::Grid,
            Ok((Flow::Wide, _)) => Self::Strip,
            _ if crate::timeline_left::names_fit(size.width) => Self::List,
            _ => Self::Column,
        }
    }

    fn buttons(self) -> [Self; 3] {
        match self {
            Self::Strip => [Self::Grid, Self::Column, Self::List],
            Self::Grid => [Self::Strip, Self::Column, Self::List],
            Self::Column => [Self::Strip, Self::Grid, Self::List],
            Self::List => [Self::Strip, Self::Grid, Self::Column],
        }
    }
}

#[derive(Default)]
pub(super) struct HistoryWindow {
    order: Option<(View, [View; 3])>,
    placements: [Option<NativePlacement>; 4],
    requested: Option<View>,
    waiting: Option<(egui::Vec2, f64)>,
    header_height: f32,
}

impl HistoryWindow {
    pub(super) fn minimum_height(&self) -> f32 {
        self.header_height + production::strip_height()
    }

    pub(super) fn closed(&mut self) {
        self.header_height = 0.0;
        self.order = None;
        self.waiting = None;
    }

    pub(super) fn header(&mut self, ui: &mut egui::Ui, outer: Size, min: Size) {
        let current = View::current(outer);
        // Ignore the old or intermediate shape until the OS completes a resize.
        // If a window manager refuses the request, use the actual shape again.
        // The layout can change before the final size arrives. Allow for pixel rounding.
        let size = egui::vec2(outer.width, outer.height);
        let waiting = self.waiting.is_some_and(|(target, until)| (target - size).abs().max_elem() > 1.0 && ui.input(|i| i.time) < until);
        if !waiting {
            self.waiting = None;
        }
        let (previous, buttons) = self.order.get_or_insert_with(|| (current, current.buttons()));
        if !waiting && let Some(slot) = buttons.iter_mut().find(|view| **view == current) {
            std::mem::swap(previous, slot);
        }
        let side = Tokens::get().form_close_size;
        let width = 3.0 * side + 2.0 * ui.spacing().item_spacing.x;
        if ui.available_size_before_wrap().x < width && outer.width >= width {
            ui.end_row();
        }
        // Rounding the spacer up at fractional DPI can wrap the last button.
        ui.add_space((ui.available_size_before_wrap().x - width).max(0.0).floor());
        for (slot, &view) in buttons.iter().enumerate() {
            let (icon, label) = match view {
                View::Strip => ("timeline_1d", tr!("ui.timeline_2d_hide")),
                View::Grid => ("timeline_2d", tr!("ui.timeline_2d_show")),
                View::Column => ("timeline_column", tr!("ui.timeline_show_column")),
                View::List => ("list", tr!("ui.timeline_show_list")),
            };
            // Another tab in this window can require a wider or taller panel.
            let fits = match view {
                View::Column => !crate::timeline_left::names_fit(min.width),
                View::Strip => !production::tall_height(min.height),
                _ => true,
            };
            let (_, bounds) = ui.allocate_space(egui::Vec2::splat(side));
            let id = ui.make_persistent_id(("history-resize", slot));
            if panel_host_control(
                ui,
                id,
                bounds,
                HostChrome {
                    label,
                    icon: Some(icon),
                    icon_only: true,
                    attention: false,
                    selected: false,
                    enabled: fits && !waiting,
                    drag: false,
                    title: false,
                    grip_only: false,
                    rtl: false,
                },
            )
            .clicked()
            {
                self.requested = Some(view);
            }
        }
        let height = ui.min_rect().height() + ui.spacing().item_spacing.y;
        if !waiting && self.header_height != height {
            self.header_height = height;
            // The parent builds the viewport before this row is measured.
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    pub(super) fn apply(
        &mut self,
        ctx: &egui::Context,
        desktop: &DesktopNativeAdapter,
        active: &InstanceId,
        parent_width: f32,
        bounds: (Size, Size),
    ) -> bool {
        let Some((current, _)) = self.order else { return false };
        let Some(target) = self.requested.take() else { return false };
        // The adapter ignores maximized windows. Its last sample could be a different view.
        if ctx.input(|i| i.viewport().maximized != Some(true) && i.viewport().fullscreen != Some(true)) {
            self.placements[current as usize] = desktop.placement(active);
        }
        let width = parent_width.max(production::tall_standard_height());
        let default = match target {
            View::Strip => egui::vec2(width, bounds.0.height),
            View::Grid => egui::vec2(width, production::tall_standard_height()),
            View::Column => egui::vec2(3.0 * Tokens::get().form_close_size + 2.0 * ctx.global_style().spacing.item_spacing.x, 440.0),
            View::List => egui::vec2(360.0, 440.0),
        };
        // A wide target can be shorter than the source's wrapped header.
        if self.minimum_height() > bounds.0.height {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(bounds.0.width, bounds.0.height)));
            self.header_height = 0.0;
        }
        let Some(size) = desktop.resize(ctx, active, self.placements[target as usize].as_ref(), default, bounds) else {
            return false;
        };
        self.waiting = Some((size, ctx.input(|i| i.time) + 0.5));
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        true
    }
}
