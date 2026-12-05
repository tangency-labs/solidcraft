//! Unit-aware numeric controls used by tool field definitions.

use super::Numeric;
use crate::ui_kit;

pub(super) fn show(ui: &mut egui::Ui, control: Numeric<'_>) -> egui::Response {
    match control {
        Numeric::BoundedLength(label, value, units, decimals, range, speed) => {
            ui_kit::row(ui, label, |ui| ui_kit::bounded_length_field(ui, value, units, decimals, range, speed))
        }
        Numeric::Continuous(label, value, range) => ui_kit::row(ui, label, |ui| ui_kit::slider(ui, value, range, Default::default())),
        Numeric::Number(label, value, range, speed, suffix) => ui_kit::row(ui, label, |ui| ui_kit::number_field(ui, value, range, speed, suffix)),
        Numeric::Integer(label, value, range, suffix) => ui_kit::row(ui, label, |ui| ui_kit::whole_number_field(ui, value, range, suffix)),
        Numeric::Unsigned(label, value, range, speed, suffix) => ui_kit::row(ui, label, |ui| ui_kit::number_field(ui, value, range, speed, suffix)),
    }
}
