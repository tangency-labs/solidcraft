//! The four offsets of an existing sheet's drawing border, committed as one undo step.

use serde_json::{Value, json};
use solidcraft_engine::geom::drawing_sheet::{DrawingBorderProfile, MAX_SIDE_MM};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit;

const SIDES: [(&str, &str, &str); 4] = [
    ("left_mm", "ui.drawing_panel.left", "drawing:margins:left"),
    ("right_mm", "ui.right", "drawing:margins:right"),
    ("top_mm", "ui.top", "drawing:margins:top"),
    ("bottom_mm", "ui.bottom", "drawing:margins:bottom"),
];

fn values(border: &DrawingBorderProfile) -> [f64; 4] {
    let m = border.margins;
    [m.left_mm, m.right_mm, m.top_mm, m.bottom_mm]
}

pub(super) fn millimetres(text: &str) -> Option<f64> {
    ui_kit::parse_number(text).filter(|n| (0.0..=MAX_SIDE_MM).contains(n))
}

pub(super) struct Editor {
    pub(super) owner: (u64, u64, u64),
    saved: [f64; 4],
    fields: [String; 4],
    saved_filing: bool,
    filing: bool,
}

impl Editor {
    pub(super) fn new(owner: (u64, u64, u64), border: &DrawingBorderProfile) -> Self {
        let saved = values(border);
        Self { owner, saved, fields: saved.map(|n| n.to_string()), saved_filing: border.filing_margin, filing: border.filing_margin }
    }

    /// Reflect undo and other commands in untouched fields while retaining unfinished edits.
    fn read_changes(&mut self, border: &DrawingBorderProfile) {
        for ((last, field), current) in self.saved.iter_mut().zip(&mut self.fields).zip(values(border)) {
            if current != *last && millimetres(field) == Some(*last) {
                *field = current.to_string();
            }
            *last = current;
        }
        if self.filing == self.saved_filing {
            self.filing = border.filing_margin;
        }
        self.saved_filing = border.filing_margin;
    }

    fn patch(&self) -> Option<Value> {
        let mut margins = json!({});
        for (((key, _, _), field), saved) in SIDES.iter().zip(&self.fields).zip(self.saved) {
            let n = millimetres(field)?;
            if n != saved {
                margins[*key] = json!(n);
            }
        }
        let mut patch = json!({});
        if margins != json!({}) {
            patch["margins"] = margins;
        }
        if self.filing != self.saved_filing {
            patch["filing_margin"] = json!(self.filing);
        }
        Some(patch)
    }

    pub(super) fn show(&mut self, app: &mut SolveApp, ui: &mut egui::Ui, border: &DrawingBorderProfile) -> bool {
        self.read_changes(border);
        let t = Tokens::get();
        ui_kit::section_heading(ui, tr!("ui.drawing_settings.border_margins_mm"));
        ui_kit::settings_form(ui, t.form_label_width, |ui| {
            for (i, ((_, label, target), text)) in SIDES.iter().zip(&mut self.fields).enumerate() {
                ui.add_enabled_ui(i != 0 || !self.filing, |ui| {
                    let warning = (ui.is_enabled() && millimetres(text).is_none()).then(|| tr!("ui.drawing_settings.invalid_margin"));
                    let (_, response) = ui_kit::checked_row(ui, solidcraft_ui_text::tr_by_id(label), text, "", warning);
                    crate::scenario::publish_target(target, response.rect);
                });
            }
        });
        let filing = ui_kit::checkbox(ui, tr!("ui.drawing_settings.filing_margin"), &mut self.filing);
        crate::scenario::publish_target("drawing:margins:filing", filing.rect);
        // Turning on the override leaves a valid typed left margin available for later use.
        // An unfinished number cannot be corrected in the disabled field, so keep its saved offset.
        if self.filing
            && let Some(field) = self.fields.first_mut()
            && millimetres(field).is_none()
            && let Some(saved) = self.saved.first()
        {
            *field = saved.to_string();
        }
        ui.add_space(t.space_8);
        ui.separator();
        let patch = self.patch();
        let changed = patch.as_ref().is_some_and(|p| p != &json!({}));
        let (cancel, apply, ok) = ui
            .horizontal_wrapped(|ui| {
                let cancel = ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal);
                let apply = ui_kit::button(ui, tr!("ui.apply"), ui_kit::Button::Enabled(changed));
                let ok = ui_kit::button(ui, tr!("ui.heading_ok"), ui_kit::Button::Enabled(patch.is_some()));
                for (key, button) in [("drawing:margins:cancel", &cancel), ("drawing:margins:apply", &apply), ("drawing:margins:ok", &ok)] {
                    crate::scenario::publish_target(key, button.rect);
                }
                (cancel.clicked(), apply.clicked(), ok.clicked())
            })
            .inner;
        if cancel || (ok && !changed) {
            return true;
        }
        if (apply || ok)
            && let Some(patch) = patch
            && super::panels::set_sheet(app, self.owner.2, patch)
        {
            // An Apply consumes this draft immediately, including when another command (or Undo)
            // runs before the next paint. The stored left value survives the filing override.
            if let Ok(drawing) = app.session.drawing("drawing.inspect")
                && let Some(border) = drawing.sheets.iter().find(|sheet| sheet.id == self.owner.2).and_then(|sheet| sheet.border.as_ref())
            {
                *self = Self::new(self.owner, border);
            }
            return ok;
        }
        false
    }
}

/// What each number field here reads `typed` as, for `typed_number_tests`: the four sides read alike.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    vec![("margin", millimetres(typed))]
}
