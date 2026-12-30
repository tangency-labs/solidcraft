//! Wheel input for the kit's scrolled strips. Camera input never reads the wheel here: it goes
//! through the app's navigation handler.

use egui::Ui;

/// Take a predominantly horizontal wheel gesture for a hovered scroll viewport.
/// Leave vertical input for its enclosing page, and leave horizontal input
/// unconsumed when this viewport is already at the requested end.
pub fn take_horizontal_wheel(ui: &Ui, offset: f32, max_offset: f32) -> f32 {
    ui.input_mut(|input| {
        let delta = input.smooth_scroll_delta;
        if delta.x == 0.0 || delta.x.abs() <= delta.y.abs() {
            return 0.0;
        }
        if (offset - delta.x).clamp(0.0, max_offset) != offset {
            input.smooth_scroll_delta.x = 0.0;
        }
        delta.x
    })
}

/// Over `ui`'s clip rect, on top of any popup, a plain vertical wheel moves a sideways strip
/// sideways. Shift and a horizontal wheel pass unchanged, as does a wheel anywhere else.
pub fn plain_wheel_sideways(ui: &Ui) {
    let over =
        ui.input(|i| i.pointer.hover_pos()).is_some_and(|pos| ui.clip_rect().contains(pos) && ui.ctx().layer_id_at(pos) == Some(ui.layer_id()));
    if over {
        ui.input_mut(|i| {
            if !i.modifiers.shift && i.smooth_scroll_delta.x == 0.0 {
                i.smooth_scroll_delta = egui::vec2(i.smooth_scroll_delta.y, 0.0);
            }
        });
    }
}

/// Give a panel the wheel delta left by its children, one movable axis at a time.
/// Boundary deltas remain available to the panel host's input fallback.
pub fn panel_scroll_offset(ctx: &egui::Context, previous: egui::Vec2, maximum: egui::Vec2) -> egui::Vec2 {
    let mut offset = previous;
    ctx.input_mut(|input| {
        if maximum.x > 0.0 && input.smooth_scroll_delta.x != 0.0 {
            offset.x = (previous.x - input.smooth_scroll_delta.x).clamp(0.0, maximum.x);
            if offset.x != previous.x {
                input.smooth_scroll_delta.x = 0.0;
            }
        }
        if maximum.y > 0.0 && input.smooth_scroll_delta.y != 0.0 {
            offset.y = (previous.y - input.smooth_scroll_delta.y).clamp(0.0, maximum.y);
            if offset.y != previous.y {
                input.smooth_scroll_delta.y = 0.0;
            }
        }
    });
    offset
}
