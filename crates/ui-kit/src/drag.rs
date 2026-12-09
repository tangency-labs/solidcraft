//! Reordering chrome shared by the ribbon and editable navigation bar.
use solidcraft_theme::Tokens;

#[derive(Clone, Copy, Debug)]
pub struct ReorderPayload<T> {
    pub id: T,
    pub from_menu: bool,
}

pub fn insertion_marker(painter: &egui::Painter, x: f32, top: f32, bottom: f32) -> egui::Rect {
    insertion_marker_with_ink(painter, x, top, bottom, Tokens::get().accent)
}

pub fn insertion_marker_with_ink(painter: &egui::Painter, x: f32, top: f32, bottom: f32, ink: egui::Color32) -> egui::Rect {
    let rect = egui::Rect::from_min_max(egui::pos2(x - 1.0, top), egui::pos2(x + 1.0, bottom));
    painter.rect_filled(rect, 1, ink);
    rect
}

/// A gap before the first centre to the right of the pointer; hostile coordinates append.
pub fn drop_index(x: f32, centres: impl IntoIterator<Item = f32>) -> usize {
    let mut count = 0;
    for centre in centres {
        if x.is_finite() && centre.is_finite() && x < centre {
            return count;
        }
        count += 1;
    }
    count
}

/// Where a dragged item of a vertical list lands: a line across the list at `y`.
pub fn insertion_line(painter: &egui::Painter, y: f32, left: f32, right: f32) -> egui::Rect {
    let rect = egui::Rect::from_min_max(egui::pos2(left, y - 1.0), egui::pos2(right, y + 1.0));
    painter.rect_filled(rect, 1, Tokens::get().accent);
    rect
}
