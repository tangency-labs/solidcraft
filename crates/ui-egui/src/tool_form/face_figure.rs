//! The drawing of one flat face as its DXF will hold it: the outline, the openings and where 0,0 is.
use cad_values::Vec2;
use egui::{Align2, FontId, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use solidcraft_engine::cmd::FaceDrawing;
use solidcraft_theme::Tokens;

/// `layers`: the openings go on a layer of their own, so they get a colour of their own.
pub(crate) fn show(ui: &mut egui::Ui, target: &str, drawing: Option<&FaceDrawing>, layers: bool) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, (width * 0.75).round()), Sense::hover());
    crate::scenario::publish_rect(target, rect);
    let t = Tokens::get();
    ui.painter().rect_filled(rect, t.control_radius, t.control_fill);
    ui.painter().rect_stroke(rect, t.control_radius, Stroke::new(1.0, t.control_border), egui::StrokeKind::Inside);
    if let Some(drawing) = drawing {
        paint(&ui.painter().with_clip_rect(rect.shrink(1.0).intersect(ui.clip_rect())), rect, drawing, layers);
    }
}

/// The drawing's box in the middle of `rect`, as large as fits with room for the zero mark.
pub(crate) fn placed(rect: Rect, drawing: &FaceDrawing) -> impl Fn(Vec2) -> Pos2 {
    let room = |side: f32| f64::from((side - 2.0 * Tokens::get().space_24).max(1.0));
    let size = drawing.max - drawing.min;
    let scale = (room(rect.width()) / size.x.max(1e-9)).min(room(rect.height()) / size.y.max(1e-9));
    let (middle, centre) = ((drawing.min + drawing.max) * 0.5, rect.center());
    move |p| pos2(centre.x + ((p.x - middle.x) * scale) as f32, centre.y - ((p.y - middle.y) * scale) as f32)
}

/// Where the mark for 0,0 goes: on it, or at the edge of the picture towards it when it is outside.
pub(crate) fn zero_mark(rect: Rect, zero: Pos2) -> (Pos2, bool) {
    let inside = rect.shrink(Tokens::get().space_12);
    if inside.contains(zero) {
        return (zero, true);
    }
    let way = zero - rect.center();
    let reach = (inside.width() * 0.5 / way.x.abs().max(1e-6)).min(inside.height() * 0.5 / way.y.abs().max(1e-6));
    (rect.center() + way * reach, false)
}

fn paint(painter: &egui::Painter, rect: Rect, drawing: &FaceDrawing, layers: bool) {
    let t = Tokens::get();
    let at = placed(rect, drawing);
    for curve in &drawing.curves {
        let ink = if layers && curve.opening { t.surface_accent } else { t.form_ink };
        painter.add(Shape::line(curve.points.iter().map(|p| at(*p)).collect(), Stroke::new(1.5, ink)));
    }
    let (mark, on_it) = zero_mark(rect, at(Vec2::ZERO));
    let arm = t.space_6;
    if on_it {
        let stroke = Stroke::new(2.0, t.form_primary);
        painter.line_segment([mark - vec2(arm, 0.0), mark + vec2(arm, 0.0)], stroke);
        painter.line_segment([mark - vec2(0.0, arm), mark + vec2(0.0, arm)], stroke);
    } else {
        let way = (mark - rect.center()).normalized();
        let (back, side) = (mark - way * (2.0 * arm), way.rot90() * arm);
        painter.add(Shape::convex_polygon(vec![mark, back + side, back - side], t.form_primary, Stroke::NONE));
    }
    // Beside the mark, on the side with room for it.
    let (x, left) = if mark.x < rect.center().x { (arm, Align2::LEFT_TOP) } else { (-arm, Align2::RIGHT_TOP) };
    let below = mark.y + arm + t.font_small < rect.bottom();
    let (y, align) = match (below, left) {
        (true, align) => (t.space_2, align),
        (false, Align2::LEFT_TOP) => (-arm, Align2::LEFT_BOTTOM),
        (false, _) => (-arm, Align2::RIGHT_BOTTOM),
    };
    painter.text(mark + vec2(x, y), align, "0,0", FontId::proportional(t.font_small), t.form_primary);
}
