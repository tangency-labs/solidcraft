//! Unit-aware numeric controls used by tool field definitions.

use super::Numeric;
use crate::ui_kit;

pub(super) fn show(ui: &mut egui::Ui, control: Numeric<'_>, drag_step: Option<f64>) -> egui::Response {
    match control {
        Numeric::BoundedLength(label, value, units, decimals, range, speed) => {
            ui_kit::row(ui, label, |ui| ui_kit::bounded_length_field_with_drag_step(ui, value, units, decimals, range, speed, drag_step))
        }
        Numeric::Continuous(label, value, range) => ui_kit::row(ui, label, |ui| ui_kit::slider(ui, value, range, Default::default())),
        Numeric::Number(label, value, range, speed, suffix) => {
            ui_kit::row(ui, label, |ui| ui_kit::number_field_with_drag_step(ui, value, range, speed, suffix, drag_step))
        }
        Numeric::Resettable(label, value, range, speed, suffix, own, reset) => ui_kit::row(ui, label, |ui| {
            let t = solidcraft_theme::Tokens::get();
            let side = egui::Vec2::splat(t.control_height);
            let width = (ui.available_width() - side.x - t.space_4).max(side.x);
            let field =
                ui.allocate_ui(egui::vec2(width, side.y), |ui| ui_kit::number_field_with_drag_step(ui, value, range, speed, suffix, drag_step)).inner;
            let (_, rect) = ui.allocate_space(side);
            // (always there, dimmed while the value is the usual one)
            ui.add_enabled_ui(own, |ui| *reset = ui_kit::bare_icon_button_at(ui, rect, "undo", "Reset").clicked());
            field
        }),
        Numeric::Integer(label, value, range, suffix) => {
            ui_kit::row(ui, label, |ui| ui_kit::whole_number_field_with_drag_step(ui, value, range, suffix, drag_step))
        }
        Numeric::Unsigned(label, value, range, speed, suffix) => {
            ui_kit::row(ui, label, |ui| ui_kit::number_field_with_drag_step(ui, value, range, speed, suffix, drag_step))
        }
    }
}
