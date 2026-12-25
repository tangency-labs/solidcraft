//! A run of history items folded into one chip: the icon, a name and the count, then, past a
//! rule, the disclosure arrow in a well of its own. The joints, feature folders and long runs of a
//! component's features use it. Open, a group's items show after its chip inside a tray that
//! reaches from the chip to its last item.
use crate::icons;
use egui::{Painter, Pos2, Rect, Stroke, pos2, vec2};
use solidcraft_theme::{TabAccent, Tokens};

/// The arrow's square well at the chip's right end.
pub const GROUP_ARROW_WELL: f32 = 20.0;
/// Chips in the History bar are this tall, and the icon sits in a square this wide.
const CHIP_SIDE: f32 = 28.0;
/// A longer name is cut at this width (the tooltip and the Browser have it whole).
pub const NAME_MAX: f32 = 96.0;
/// Items past the history marker fade like feature chips do.
pub const DIM_OPACITY: f32 = 0.42;
/// How far an open group's tray reaches past its chip and its last item.
pub const HISTORY_TRAY_PAD: f32 = 4.0;
/// How strongly a tray's edge takes the accent.
const TRAY_EDGE: f32 = 0.6;

/// The tray behind an open group in the History bar, from `left` to `right` around chips whose
/// tops are at `chip_top`, `depth` trays deep. An outer tray takes the accent's soft tint and a
/// tray inside one the bar's own colour, so each level stands apart from the one around it;
/// deeper trays hug the chips a little closer.
pub fn history_tray(left: f32, right: f32, chip_top: f32, depth: usize, accent: TabAccent) -> egui::Shape {
    let t = Tokens::get();
    let inset = (HISTORY_TRAY_PAD - depth as f32).max(1.0);
    let rect = Rect::from_min_max(pos2(left, chip_top - inset), pos2(right.max(left), chip_top + CHIP_SIDE + inset));
    let fill = if depth.is_multiple_of(2) { accent.soft } else { t.timeline };
    let edge = Stroke::new(1.0, accent.color.gamma_multiply(TRAY_EDGE));
    egui::Shape::Rect(egui::epaint::RectShape::new(rect, f32::from(t.radius_sm) + inset, fill, edge, egui::StrokeKind::Inside))
}

/// How much of an even tray's tint shows in the 2D Timeline, whose grid stays readable through it.
const TRAY_WASH: f32 = 0.3;

/// The tray behind an open group in the 2D Timeline: [`history_tray`]'s colours around `rect`,
/// from the group's header down through the component rows.
pub fn history_tray_2d(rect: Rect, depth: usize, accent: TabAccent) -> egui::Shape {
    let t = Tokens::get();
    let rect = rect.shrink2(vec2(depth as f32, 0.0));
    let fill = if depth.is_multiple_of(2) { accent.soft.gamma_multiply(TRAY_WASH) } else { t.timeline };
    let edge = Stroke::new(1.0, accent.color.gamma_multiply(TRAY_EDGE));
    egui::Shape::Rect(egui::epaint::RectShape::new(rect, t.radius_sm, fill, edge, egui::StrokeKind::Inside))
}

/// The arrow between two steps of the History bar's path, from `at` (its left middle). Returns
/// where it ends. Tokens: form_dim.
pub fn history_crumb_arrow(p: &Painter, at: Pos2) -> f32 {
    let t = Tokens::get();
    let side = t.form_section_icon_size;
    icons::paint_ink(p, Rect::from_center_size(pos2(at.x + side / 2.0, at.y), vec2(side, side)), "chevron_right", t.form_dim);
    at.x + side
}

pub struct HistoryGroupChip<'a> {
    pub icon: &'a str,
    /// Shown before the count; empty for none.
    pub name: &'a str,
    pub count: usize,
    /// The grouped items are shown one by one after the chip.
    pub open: bool,
    /// Something inside the folded group is selected.
    pub selected: bool,
    /// Something inside is under the pointer elsewhere (in the viewport).
    pub hovered: bool,
    /// Everything inside is past the history marker.
    pub dim: bool,
    pub error: bool,
    pub warning: bool,
    pub accent: TabAccent,
}

impl HistoryGroupChip<'_> {
    pub fn name_width(&self, p: &Painter) -> f32 {
        if self.name.is_empty() {
            return 0.0;
        }
        let t = Tokens::get();
        let galley = p.layout_no_wrap(self.name.to_owned(), egui::FontId::proportional(t.font_small), t.text);
        galley.size().x.min(NAME_MAX) + t.space_4
    }

    pub fn count_text(&self, p: &Painter) -> std::sync::Arc<egui::Galley> {
        let t = Tokens::get();
        let ink = if self.name.is_empty() { t.text } else { t.text_dim };
        p.layout_no_wrap(self.count.to_string(), egui::FontId::proportional(t.font_small), ink)
    }

    /// The chip's width; its height is that of a feature chip.
    pub fn width(&self, p: &Painter) -> f32 {
        let t = Tokens::get();
        CHIP_SIDE + t.space_3 + self.name_width(p) + self.count_text(p).size().x + t.space_6 + 1.0 + t.space_3 + GROUP_ARROW_WELL + t.space_4
    }

    pub fn size(&self, p: &Painter) -> egui::Vec2 {
        vec2(self.width(p), CHIP_SIDE)
    }

    /// The arrow's well in a chip drawn at `rect`.
    pub fn well(rect: Rect) -> Rect {
        let t = Tokens::get();
        Rect::from_center_size(pos2(rect.right() - t.space_4 - GROUP_ARROW_WELL / 2.0, rect.center().y), vec2(GROUP_ARROW_WELL, GROUP_ARROW_WELL))
    }

    /// Whether `pointer` is on the arrow: from the rule to the chip's end.
    pub fn on_arrow(rect: Rect, pointer: Option<Pos2>) -> bool {
        pointer.is_some_and(|q| q.x >= Self::well(rect).left() - Tokens::get().space_3)
    }

    /// Paints the chip at `rect`; `pointer` is where the pointer is while it is over the chip. The
    /// arrow's well lights up under the pointer, and the chip takes the accent while its items are
    /// shown one by one or while it holds the selection.
    pub fn paint(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) {
        let t = Tokens::get();
        let mut p = painter.clone();
        if self.dim {
            p.multiply_opacity(DIM_OPACITY);
        }
        let on_arrow = Self::on_arrow(rect, pointer);
        let (fill, edge) = self.colours(pointer.is_some() && !on_arrow);
        p.rect(rect, t.radius_sm, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let square = Rect::from_min_size(rect.min, vec2(CHIP_SIDE, CHIP_SIDE));
        icons::paint_icon(&p, square.shrink(t.space_4), self.icon, f32::from(t.icon.a()) / 255.0);
        let mut x = square.right() - t.space_4 + t.space_3;
        if !self.name.is_empty() {
            let galley = p.layout_no_wrap(self.name.to_owned(), egui::FontId::proportional(t.font_small), t.text);
            let clip = Rect::from_min_max(pos2(x, rect.top()), pos2(x + NAME_MAX, rect.bottom()));
            p.with_clip_rect(clip.intersect(p.clip_rect())).galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, t.text);
            x += self.name_width(&p);
        }
        let count = self.count_text(&p);
        p.galley(pos2(x, rect.center().y - count.size().y / 2.0), count, t.text);
        let well = Self::well(rect);
        let rule = well.left() - t.space_3;
        p.line_segment([pos2(rule, rect.top() + t.space_6), pos2(rule, rect.bottom() - t.space_6)], Stroke::new(1.0, edge));
        self.paint_arrow(&p, well, on_arrow);
        self.paint_mark(&p, square.right_top());
    }

    /// The chip's fill and edge: an error first, then the accent while it is open or selected.
    fn colours(&self, lit: bool) -> (egui::Color32, egui::Color32) {
        let t = Tokens::get();
        if self.error {
            (t.form_error_fill, t.form_error)
        } else if self.open || self.selected {
            (self.accent.soft, self.accent.color)
        } else if self.hovered || lit {
            (t.hover, t.border)
        } else {
            (t.timeline_item, t.border)
        }
    }

    fn paint_arrow(&self, p: &Painter, well: Rect, on_arrow: bool) {
        let t = Tokens::get();
        let ink = match (self.open, on_arrow) {
            (true, true) => {
                p.rect_filled(well, t.radius_sm, self.accent.color);
                t.on_accent
            }
            (false, true) => {
                p.rect_filled(well, t.radius_sm, t.control_border);
                t.form_ink
            }
            (true, false) => t.form_ink,
            (false, false) => t.form_dim,
        };
        crate::disclosure(p, well.center(), self.open, ink);
    }

    /// The error or warning mark, its right top corner at `at`.
    fn paint_mark(&self, p: &Painter, at: Pos2) {
        if self.error || self.warning {
            let side = Tokens::get().space_10;
            let rect = Rect::from_min_size(at - vec2(side, 0.0), vec2(side, side));
            icons::paint_icon(p, rect, if self.error { "error" } else { "warning" }, 1.0);
        }
    }

    /// The name on one line at most `width` long, ending in an ellipsis where it is cut.
    fn name_within(&self, p: &Painter, width: f32) -> std::sync::Arc<egui::Galley> {
        let t = Tokens::get();
        let mut job = egui::text::LayoutJob::simple_singleline(self.name.to_owned(), egui::FontId::proportional(t.font_small), t.text);
        job.wrap = egui::text::TextWrapping { max_width: width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('\u{2026}') };
        p.layout_job(job)
    }

    /// The chip as a header over an open group's columns in the 2D Timeline: [`Self::paint`]'s
    /// parts in the lower `rect`, with the arrow at its right end.
    pub fn paint_header(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) {
        let t = Tokens::get();
        let mut p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        if self.dim {
            p.multiply_opacity(DIM_OPACITY);
        }
        let (fill, edge) = self.colours(pointer.is_some());
        p.rect(rect, t.radius_sm, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let square = Rect::from_min_size(rect.min, vec2(rect.height(), rect.height()));
        icons::paint_icon(&p, square.shrink(t.space_2), self.icon, f32::from(t.icon.a()) / 255.0);
        let well = Rect::from_min_max(pos2(rect.right() - rect.height(), rect.top()), rect.max);
        let rule = well.left() - 1.0;
        let count = self.count_text(&p);
        let left = square.right() + t.space_3;
        // A header scrolled nearly out of view keeps its icon and arrow only.
        let room = rule - t.space_4 - left - count.size().x;
        if room > 0.0 {
            let name = self.name_within(&p, room - t.space_4);
            let line = rect.with_min_x(left);
            let after = rect.with_min_x(left + name.size().x + t.space_4);
            p.galley(egui::Align2::LEFT_CENTER.align_size_within_rect(name.size(), line).min, name, t.text);
            p.galley(egui::Align2::LEFT_CENTER.align_size_within_rect(count.size(), after).min, count, t.text);
        }
        p.line_segment([pos2(rule, rect.top() + t.space_4), pos2(rule, rect.bottom() - t.space_4)], Stroke::new(1.0, edge));
        self.paint_arrow(&p, well.shrink(t.space_2), pointer.is_some_and(|q| q.x >= rule));
        self.paint_mark(&p, square.right_top());
    }

    /// The chip stood upright in one column of the 2D Timeline: the icon at the top, the name
    /// turned to read downwards in the middle, and the count and the arrow past a rule at the foot.
    pub fn paint_upright(&self, painter: &Painter, rect: Rect, pointer: Option<Pos2>) {
        let t = Tokens::get();
        let mut p = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        if self.dim {
            p.multiply_opacity(DIM_OPACITY);
        }
        let foot = rect.bottom() - GROUP_ARROW_WELL - t.space_2;
        let on_arrow = pointer.is_some_and(|q| q.y >= foot);
        let (fill, edge) = self.colours(pointer.is_some() && !on_arrow);
        p.rect(rect, t.radius_sm, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let square = Rect::from_center_size(pos2(rect.center().x, rect.top() + CHIP_SIDE / 2.0), vec2(CHIP_SIDE, CHIP_SIDE));
        icons::paint_icon(&p, square.shrink(t.space_4), self.icon, f32::from(t.icon.a()) / 255.0);
        let middle = Rect::from_min_max(pos2(rect.left(), square.bottom() - t.space_2), pos2(rect.right(), foot - t.space_2));
        if let Some(name) = self.upright_name(&p, middle) {
            p.add(name);
        }
        p.line_segment([pos2(rect.left() + t.space_6, foot), pos2(rect.right() - t.space_6, foot)], Stroke::new(1.0, edge));
        let well = Rect::from_min_max(pos2(rect.right() - GROUP_ARROW_WELL, foot + 1.0), rect.max).shrink(t.space_2);
        let count = self.count_text(&p);
        let beside = well.with_min_x(rect.left()).with_max_x(well.left());
        p.galley(egui::Align2::CENTER_CENTER.align_size_within_rect(count.size(), beside).min, count, t.text);
        self.paint_arrow(&p, well, on_arrow);
        self.paint_mark(&p, square.right_top());
    }

    /// The name turned a quarter to the right, centred both ways in `area`.
    fn upright_name(&self, p: &Painter, area: Rect) -> Option<egui::epaint::TextShape> {
        let t = Tokens::get();
        if self.name.is_empty() || area.height() < t.font_small {
            return None;
        }
        let name = self.name_within(p, area.height());
        // The text turns about its left top corner, which then is the right top one.
        let at = area.center() + vec2(name.size().y, -name.size().x) / 2.0;
        Some(egui::epaint::TextShape::new(at, name, t.text).with_angle(std::f32::consts::FRAC_PI_2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 2D Timeline's folded group: its name is centred in the card, short or cut to fit.
    #[test]
    fn an_upright_name_is_centred_in_its_card() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            for name in ["Cap", "A long group name that does not fit in the card"] {
                let chip = HistoryGroupChip {
                    icon: "feature_group",
                    name,
                    count: 2,
                    open: false,
                    selected: false,
                    hovered: false,
                    dim: false,
                    error: false,
                    warning: false,
                    accent: TabAccent::current(ui.ctx()),
                };
                let area = Rect::from_min_size(pos2(100.0, 40.0), vec2(38.0, 90.0));
                let shape = chip.upright_name(ui.painter(), area).expect("a name");
                assert_eq!(shape.galley.elided, name.len() > 10, "{name}");
                let drawn = Rect::from_two_pos(shape.pos, shape.pos + vec2(-shape.galley.size().y, shape.galley.size().x));
                assert!((drawn.center() - area.center()).length() < 1.0, "{name}: {drawn:?} in {area:?}");
                assert!(area.expand(0.5).contains_rect(drawn), "{name}: {drawn:?} in {area:?}");
            }
        });
    }
}
