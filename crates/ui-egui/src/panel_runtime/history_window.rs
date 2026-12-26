//! Quick sizes for the native History window. The actual window shape still
//! selects the view, including after a manual resize.
use solidcraft_engine::panels::{Flow, InstanceId, Size, Zone, responsive};
use solidcraft_theme::Tokens;

use super::{DesktopNativeAdapter, NativePlacement, NativeResize, PendingResize, native_window_chrome, production};
use crate::ui_kit::{Container, HostChrome, Surface, panel_host_control};

fn panel_frame(ctx: &egui::Context) -> egui::Frame {
    Container::new(ctx, Surface::Panel).edge_frame(Tokens::get().dialog_body)
}

pub(super) fn constrain(ctx: &egui::Context, min: &mut Size, max: Size) {
    // Keep room for two controls even at the narrowest column width.
    let width = 2.0 * Tokens::get().form_close_size + ctx.global_style().spacing.item_spacing.x;
    let margin = panel_frame(ctx).total_margin().sum();
    min.width = min.width.max(width + margin.x).min(max.width);
    min.height = min.height.max(native_window_chrome(ctx, true) + production::strip_height() + margin.y).min(max.height);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Strip,
    Grid,
    Column,
    List,
}

impl View {
    fn current(size: Size, body_width: f32) -> Self {
        match responsive(Zone::Window, size, None) {
            Ok((Flow::Wide, _)) if production::tall_height(size.height) => Self::Grid,
            Ok((Flow::Wide, _)) => Self::Strip,
            _ if crate::timeline_left::names_fit(body_width) => Self::List,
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
    plans: [Option<NativeResize>; 4],
    requested: Option<View>,
    waiting: Option<(View, PendingResize)>,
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

    /// Only a confirmed resize supersedes a pending automatic fit after a drop.
    pub(super) fn prepare(
        &mut self,
        ctx: &egui::Context,
        desktop: &DesktopNativeAdapter,
        active: &InstanceId,
        parent_width: f32,
        bounds: (Size, Size),
    ) -> bool {
        let width = parent_width.max(production::tall_standard_height());
        let row = egui::vec2(3.0 * Tokens::get().form_close_size + 2.0 * ctx.global_style().spacing.item_spacing.x, 440.0);
        for (view, default) in [
            (View::Strip, egui::vec2(width, bounds.0.height)),
            (View::Grid, egui::vec2(width, production::tall_standard_height())),
            (View::Column, row + panel_frame(ctx).total_margin().sum()),
            (View::List, egui::vec2(360.0, 440.0)),
        ] {
            let saved = self.placements[view as usize].as_ref();
            let plan = |max| desktop.plan_resize(ctx, active, saved, default, (bounds.0, max));
            self.plans[view as usize] = plan(bounds.1).and_then(|resize| {
                let size = resize.size();
                let mut max = bounds.1;
                // Fitting to a short or narrow monitor can reverse the aspect
                // ratio. Refit the other dimension and the window corner.
                match view {
                    View::Grid if size.x < size.y => max.height = size.x,
                    View::List if size.x >= size.y => max.width = size.y - 2.0,
                    _ => return Some(resize),
                }
                plan(max)
            });
        }
        let Some((target, pending)) = &mut self.waiting else { return false };
        if !pending.arrived(ctx) && !pending.timed_out(ctx) {
            return false;
        }
        // A window manager may adjust the requested size to its work area.
        // Keep that result if it still displays the requested view.
        let size = ctx.content_rect().size();
        let body_width = (ctx.content_rect() - panel_frame(ctx).total_margin()).width();
        let applied = View::current(Size { width: size.x, height: size.y }, body_width) == *target;
        if !applied {
            pending.restore(ctx);
        }
        self.waiting = None;
        applied
    }

    pub(super) fn resizing(&self) -> bool {
        self.waiting.is_some()
    }

    // Validate the final shape, including other tabs' minimum sizes, before
    // a click can move or unmaximize the window.
    fn fits(plan: Option<&NativeResize>, view: View, inset: f32) -> bool {
        plan.is_some_and(|plan| {
            let size = plan.size();
            View::current(Size { width: size.x, height: size.y }, size.x - inset) == view
        })
    }

    pub(super) fn header(&mut self, ui: &mut egui::Ui, outer: Size) {
        let body_width = ui.max_rect().width();
        let inset = outer.width - body_width;
        let current = View::current(outer, body_width);
        let waiting = self.resizing();
        let (previous, buttons) = self.order.get_or_insert_with(|| (current, current.buttons()));
        if !waiting && let Some(slot) = buttons.iter_mut().find(|view| **view == current) {
            std::mem::swap(previous, slot);
        }
        let side = Tokens::get().form_close_size;
        let width = 3.0 * side + 2.0 * ui.spacing().item_spacing.x;
        if ui.available_size_before_wrap().x < width && body_width >= width {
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
            let fits = Self::fits(self.plans[view as usize].as_ref(), view, inset);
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
        let height = panel_frame(ui.ctx()).outer_rect(ui.min_rect()).height() + ui.spacing().item_spacing.y;
        if !waiting && self.header_height != height {
            self.header_height = height;
            // The parent builds the viewport before this row is measured.
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    pub(super) fn apply(&mut self, ctx: &egui::Context, desktop: &DesktopNativeAdapter, active: &InstanceId, bounds: (Size, Size)) {
        let Some((current, _)) = self.order else { return };
        // Maximizing can change views. Remember each normal window before that
        // happens, leaving intermediate frames of an OS resize out.
        if !self.resizing() && ctx.input(|i| i.viewport().maximized != Some(true) && i.viewport().fullscreen != Some(true)) {
            self.placements[current as usize] = desktop.placement(active);
        }
        let Some(target) = self.requested.take() else { return };
        let Some(resize) = self.plans[target as usize].take() else { return };
        // A wide target can be shorter than the source's wrapped header.
        if self.minimum_height() > bounds.0.height {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(bounds.0.width, bounds.0.height)));
            self.header_height = 0.0;
        }
        self.waiting = Some((target, resize.send(ctx)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel_runtime::NativeMonitor;

    #[test]
    fn history_window_fits_the_list_and_waits_for_the_actual_resize() {
        let ctx = egui::Context::default();
        let desktop = DesktopNativeAdapter::default();
        let active = InstanceId::new("history").unwrap();
        let min = Size { width: 58.0, height: 74.0 };
        let max = Size { width: 2000.0, height: 1200.0 };
        desktop.landing(&ctx, &active, egui::Pos2::ZERO, min, (min, max)).unwrap();
        desktop.update_monitors(|| {
            vec![NativeMonitor {
                name: None,
                bounds: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)),
                scale: 2.0,
                primary: true,
            }]
        });
        let mut window = HistoryWindow::default();
        window.prepare(&ctx, &desktop, &active, 900.0, (min, max));
        let list = window.plans[View::List as usize].as_ref().unwrap().size();
        assert!(list.x < list.y && list.y <= 360.0 && crate::timeline_left::names_fit(list.x));
        let wide_tab = Size { width: 360.0, ..min };
        window.prepare(&ctx, &desktop, &active, 900.0, (wide_tab, max));
        assert!(window.plans[View::List as usize].is_none());

        // The layout is tall, but the frame can leave too little room for names.
        let outer = Size { width: crate::ui_kit::history_width(true) - 10.0, height: 440.0 };
        assert!(matches!(View::current(outer, outer.width), View::List));
        assert!(matches!(View::current(outer, outer.width - 1.0), View::Column));

        // The grid shrinks on a portrait display and is unavailable if it
        // cannot reach its minimum height.
        let portrait = Size { width: 200.0, ..max };
        window.prepare(&ctx, &desktop, &active, 900.0, (min, portrait));
        let grid = window.plans[View::Grid as usize].as_ref().unwrap().size();
        assert!(grid.x >= grid.y && production::tall_height(grid.y));
        let narrow = Size { width: 130.0, ..max };
        window.prepare(&ctx, &desktop, &active, 900.0, (min, narrow));
        let grid = window.plans[View::Grid as usize].as_ref().unwrap().size();
        assert!(!production::tall_height(grid.y));
        assert!(!HistoryWindow::fits(window.plans[View::Grid as usize].as_ref(), View::Grid, 0.0));
        window.waiting = Some((View::List, desktop.plan_resize(&ctx, &active, None, list, (min, max)).unwrap().send(&ctx)));
        assert!(!window.prepare(&ctx, &desktop, &active, 900.0, (min, max)));
        assert!(window.resizing());
        let _ = ctx.run_ui(egui::RawInput { time: Some(1.0), ..Default::default() }, |ui| {
            assert!(!window.prepare(ui.ctx(), &desktop, &active, 900.0, (min, max)));
            assert!(!window.resizing(), "a refused resize releases the automatic fit");
        });
        window.waiting = Some((View::List, desktop.plan_resize(&ctx, &active, None, list, (min, max)).unwrap().send(&ctx)));
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, list)), time: Some(1.1), ..Default::default() };
        let _ = ctx.run_ui(raw, |ui| assert!(window.prepare(ui.ctx(), &desktop, &active, 900.0, (min, max))));
        assert!(!window.resizing());

        window.waiting = Some((View::List, desktop.plan_resize(&ctx, &active, None, list, (min, max)).unwrap().send(&ctx)));
        let adjusted = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 330.0));
        let raw = egui::RawInput { screen_rect: Some(adjusted), time: Some(2.0), ..Default::default() };
        let _ = ctx.run_ui(raw, |ui| assert!(window.prepare(ui.ctx(), &desktop, &active, 900.0, (min, max))));
        assert!(!window.resizing());
    }
}
