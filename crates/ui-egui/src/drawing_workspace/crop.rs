//! The crop of a section view as Edit View shows it (#33382): the whole view, or a circle or a
//! rectangle of it, typed on the section's own plane, with or without its outline.
use egui::Ui;
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::view::{DetailBoundary, SectionCrop};

use super::detail::RegionRows;
use crate::ui_kit;

/// A section view's crop as its rows edit it.
pub(super) struct CropEdit {
    /// The crop saved when the rows were read.
    read: Option<SectionCrop>,
    /// The region as typed; none shows the whole view.
    region: Option<RegionRows>,
    /// The rows as first shown: while they still read so, the region is left as it is.
    shown: Option<RegionRows>,
    border: bool,
}

impl CropEdit {
    pub(super) fn of(read: Option<SectionCrop>) -> CropEdit {
        let region = read.map(|crop| RegionRows::of(crop.region));
        CropEdit { read, shown: region.clone(), region, border: read.is_some_and(|crop| crop.border) }
    }

    /// Whether the rows read as a crop, or as none.
    fn valid(&self) -> bool {
        self.region.as_ref().is_none_or(|rows| rows.boundary().is_some())
    }

    /// Adds what the rows change to the `drawing.view.edit` settings `set`.
    pub(super) fn change(&self, set: &mut serde_json::Map<String, Value>) {
        let Some(rows) = &self.region else {
            if self.read.is_some() {
                set.insert("crop".into(), Value::Null);
            }
            return;
        };
        if self.shown.as_ref() != Some(rows)
            && let Some(typed) = rows.boundary()
            && self.read.map(|crop| crop.region) != Some(typed)
        {
            set.insert("crop".into(), json!(typed));
        }
        if self.border != self.read.is_some_and(|crop| crop.border) {
            set.insert("border".into(), json!(self.border));
        }
    }

    /// Draws the rows this frame; false while they don't read as a crop. `start` is the region a crop
    /// starts from, asked for when a shape is first chosen.
    pub(super) fn show(&mut self, ui: &mut Ui, start: impl FnOnce() -> Option<DetailBoundary>) -> bool {
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.crop"));
        let was = self.region.as_ref().map_or(0, |rows| if rows.circle { 1 } else { 2 });
        let mut kind = was;
        let labels = [tr!("ui.drawing_panel.crop_none"), tr!("ui.drawing_detail.circle"), tr!("ui.drawing_detail.rectangle")];
        let row = ui_kit::choice_row(ui, tr!("ui.drawing_detail.shape"), "drawing:edit:crop", &mut kind, &labels);
        crate::scenario::publish_handle("drawing:edit:crop", row.rect.right_center() - egui::vec2(12.0, 0.0));
        if kind == 0 {
            self.region = None;
        } else if kind != was {
            // The other shape of the same middle and size; a first one starts from the view.
            let from = match &self.region {
                Some(rows) => rows.boundary(),
                None => start(),
            };
            let from = from.map(|region| if matches!(region, DetailBoundary::Circle { .. }) == (kind == 1) { region } else { region.switched() });
            self.region = from.map(RegionRows::of).or(self.region.take());
        }
        let Some(rows) = &mut self.region else { return true };
        let [x, y] = &mut rows.centre;
        let [a, b] = &mut rows.size;
        let centre = tr!("ui.center");
        let mut fields = vec![("drawing:edit:crop_x", format!("{centre} X"), x), ("drawing:edit:crop_y", format!("{centre} Y"), y)];
        if rows.circle {
            fields.push(("drawing:edit:crop_radius", tr!("ui.radius").to_owned(), a));
        } else {
            fields.push(("drawing:edit:crop_width", tr!("ui.width").to_owned(), a));
            fields.push(("drawing:edit:crop_height", tr!("ui.height").to_owned(), b));
        }
        for (handle, label, text) in fields {
            let (_, field) = ui_kit::row(ui, &label, |ui| ui_kit::text_field_reserving(ui, text, "0", 0.0));
            crate::scenario::publish_target(handle, field.rect);
        }
        ui_kit::checkbox(ui, tr!("ui.drawing_panel.border"), &mut self.border);
        let valid = self.valid();
        if !valid {
            ui_kit::text(ui, tr!("ui.drawing_panel.crop_unread"), ui_kit::Text::Error("ui.drawing_panel.crop_unread"));
        }
        valid
    }
}
