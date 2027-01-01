//! The numbered disc that pairs a value in a panel with its counterpart in the view (#45711).

use egui::{Color32, Painter, Pos2, Response, Stroke, Ui, vec2};
use solidcraft_theme::Tokens;

use super::BackingTooltipExt as _;

/// A numbered disc: its number, the colour it shares with its counterpart, whether it is pointed
/// out now, and whether it stays so.
#[derive(Clone, Copy, Debug)]
pub struct NumberMark {
    pub number: usize,
    pub colour: Color32,
    pub lit: bool,
    pub kept: bool,
}

impl NumberMark {
    /// The disc's radius when it is not lit.
    pub const RADIUS: f32 = 7.0;

    /// The disc at `centre` on `ground`: an outline with its number, or filled and larger when lit.
    /// A kept one has a second ring.
    pub fn paint(&self, painter: &Painter, centre: Pos2, ground: Color32) {
        let t = Tokens::get();
        let radius = if self.lit { Self::RADIUS + 1.0 } else { Self::RADIUS };
        let (fill, ink) = if self.lit { (self.colour, ground) } else { (ground, self.colour) };
        painter.circle(centre, radius, fill, Stroke::new(1.4, self.colour));
        if self.kept {
            painter.circle_stroke(centre, radius + 2.0, Stroke::new(1.0, self.colour));
        }
        let font = crate::type_face::semibold(t.font_small);
        super::paint_anchored(painter, centre, egui::Align2::CENTER_CENTER, self.number.to_string(), font, ink);
    }
}

/// `mark` as a toggle in a row: `name` is what it reads as, `tip` what a click does. Tokens:
/// `row_height, radius_sm, form_primary, form_fill`.
pub fn number_mark(ui: &mut Ui, mark: &NumberMark, name: &str, tip: &str) -> Response {
    let t = Tokens::get();
    let size = vec2(2.0 * (NumberMark::RADIUS + 3.0), super::row_height());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), mark.kept, name));
    let lit = NumberMark { lit: mark.lit || response.hovered(), ..*mark };
    lit.paint(ui.painter(), rect.center(), t.dialog_body);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.form_primary), egui::StrokeKind::Inside);
    }
    solidcraft_ui_registry::publish_target(&format!("dialog:mark:{name}"), rect);
    response.backing_on_hover_text(tip)
}
