//! A side view to scale with its dimensions (`Accessory::Drawing`), in the look of the Weld panel's section (`weld_figures`):
//! parts grey with a dark outline, the weld in the accent colour, a dimension a thin line with a tick across each end.
//!
//! A dimension's `offset` is its lane, counted from 1 away from the drawing: above it where the dimension runs from left to
//! right and the lane is positive, below it where it is negative, and on its right for one that runs upwards.

use egui::{Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{Drawing, DrawingDimension, DrawingInk, DrawingOutline};
use solidcraft_ui_text::tr_by_id;

/// Outlines, dimension lines and extension lines, as in `weld_figures`.
const OUTLINE: f32 = 1.2;
const DIMENSION: f32 = 0.9;
const THIN: f32 = 0.6;
/// Half the length of a dimension's end tick.
const TICK: f32 = 3.0;
/// Between two dimension lines beside the drawing, and round a text.
const LANE: f32 = 9.0;
const GAP: f32 = 5.0;
/// The most of the panel's width the drawing is high.
const HIGH: f32 = 0.6;

/// Whether a dimension runs from left to right; else it runs upwards.
fn level(dim: &DrawingDimension) -> bool {
    (dim.from[1] - dim.to[1]).abs() < 1e-9
}

/// Where everything goes, from the field's upper left corner.
struct Laid {
    height: f32,
    scale: f32,
    /// Where the drawing's least x and greatest y are, in the field and in the drawing.
    corner: [f32; 2],
    from: [f64; 2],
    /// Where each dimension's line runs: its height, or how far from the left.
    lines: Vec<f32>,
    texts: Vec<Rect>,
}

impl Laid {
    fn at(&self, p: [f64; 2]) -> Pos2 {
        let off = [(p[0] - self.from[0]) as f32, (self.from[1] - p[1]) as f32];
        pos2(self.corner[0] + off[0] * self.scale, self.corner[1] + off[1] * self.scale)
    }
}

/// The box round `outlines`: from the least to the greatest x, and y. `None` where it has no width or no height.
pub(super) fn bounds(outlines: &[DrawingOutline]) -> Option<[[f64; 2]; 2]> {
    let span = |axis: usize| {
        let all = outlines.iter().flat_map(|outline| &outline.points).map(|p| p[axis]);
        all.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], v| [low.min(v), high.max(v)])
    };
    let spans = [span(0), span(1)];
    spans.iter().all(|[low, high]| (high - low).is_finite() && high > low).then_some(spans)
}

/// Lays `drawing` out in `width`, its dimensions' texts being of the sizes `texts`. `None` without a room or a drawing.
fn lay(drawing: &Drawing, texts: &[Vec2], width: f32) -> Option<Laid> {
    let [[x0, x1], [y0, y1]] = bounds(&drawing.outlines)?;
    let (wide, high) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let dims = || drawing.dimensions.iter().zip(texts);
    let lane = |dim: &DrawingDimension| dim.offset.abs() as f32;
    let lanes = |on: &dyn Fn(&DrawingDimension) -> bool| dims().filter(|(dim, _)| on(dim)).map(|(dim, _)| lane(dim)).fold(0.0, f32::max);
    let (above, below) = (lanes(&|dim| level(dim) && dim.offset > 0.0), lanes(&|dim| level(dim) && dim.offset < 0.0));
    let beside = lanes(&|dim| !level(dim));
    let text = texts.iter().map(|size| size.y).fold(0.0, f32::max);
    let column = dims().filter(|(dim, _)| !level(dim)).map(|(_, size)| size.x).fold(0.0, f32::max);
    let row = text + GAP;
    let right = if beside > 0.0 { beside * LANE + 2.0 * GAP + column } else { 0.0 };
    let room = width - right - 2.0 * GAP;
    if !(room > 4.0 * GAP) {
        return None;
    }
    let scale = (room / wide).min(HIGH * width / high);
    let (left, top) = (GAP + (room - wide * scale) / 2.0, GAP + above * row);
    let (edge, bottom) = (left + wide * scale + GAP, top + high * scale);
    let mut laid = Laid { height: bottom + below * row + GAP, scale, corner: [left, top], from: [x0, y1], lines: Vec::new(), texts: Vec::new() };

    for (dim, size) in dims() {
        let middle = Rect::from_center_size(laid.at(dim.from).lerp(laid.at(dim.to), 0.5), *size);
        if level(dim) {
            let line = if dim.offset > 0.0 { top - GAP / 2.0 - (lane(dim) - 1.0) * row } else { bottom + lane(dim) * row };
            // over its line, and no farther right than where the lines beside the drawing begin
            let from = middle.left().min(edge - size.x).max(0.0);
            laid.lines.push(line);
            laid.texts.push(Rect::from_min_size(pos2(from, line - 1.0 - size.y), *size));
        } else {
            laid.lines.push(edge + (lane(dim) - 0.5) * LANE);
            laid.texts.push(Rect::from_min_size(pos2(edge + beside * LANE + GAP, middle.top()), *size));
        }
    }
    // the texts beside the drawing in one column, each at its line's middle or right under the one before it
    let mut order: Vec<usize> = drawing.dimensions.iter().enumerate().filter(|(_, dim)| !level(dim)).map(|(i, _)| i).collect();
    order.retain(|i| *i < laid.texts.len());
    order.sort_by(|a, b| laid.texts[*a].top().total_cmp(&laid.texts[*b].top()));
    let mut free = 0.0_f32;
    for i in order {
        let place = &mut laid.texts[i];
        *place = place.translate(vec2(0.0, (free - place.top()).max(0.0)));
        free = place.bottom() + 1.0;
    }
    laid.height = laid.height.max(free);
    Some(laid)
}

/// An upright extension line at `x`, broken where it would run through a text.
fn upright(painter: &Painter, x: f32, [a, b]: [f32; 2], texts: &[Rect], stroke: Stroke) {
    let (mut from, to) = (a.min(b), a.max(b));
    let mut crossed: Vec<&Rect> = texts.iter().filter(|text| text.x_range().contains(x)).collect();
    crossed.sort_by(|a, b| a.top().total_cmp(&b.top()));
    for text in crossed {
        if text.top() > from && text.top() < to {
            painter.vline(x, from..=text.top(), stroke);
        }
        if text.top() < to {
            from = from.max(text.bottom());
        }
    }
    if from < to {
        painter.vline(x, from..=to, stroke);
    }
}

/// Pieces of one ink that touch, as one shape in `colour`. The outline is twice as wide and under the fills: what is left of it
/// runs round them all.
fn fill(painter: &Painter, shapes: &[Vec<Pos2>], colour: Color32, outline: Stroke) {
    let outline = Stroke::new(2.0 * outline.width, outline.color);
    painter.extend(shapes.iter().map(|shape| Shape::closed_line(shape.clone(), outline)));
    painter.extend(shapes.iter().map(|shape| Shape::convex_polygon(shape.clone(), colour, Stroke::NONE)));
}

/// `drawing` without its dimensions, each point where `at` puts it: its pieces in the order given, those of one ink that follow
/// each other as one shape over the ones before, and then its lines.
pub(super) fn paint(painter: &Painter, drawing: &Drawing, at: impl Fn([f64; 2]) -> Pos2) {
    let t = &Tokens::get();
    let placed = |outline: &DrawingOutline| outline.points.iter().map(|p| at(*p)).collect::<Vec<Pos2>>();
    let closed: Vec<&DrawingOutline> = drawing.outlines.iter().filter(|outline| outline.closed && outline.points.len() > 2).collect();
    for run in closed.chunk_by(|a, b| a.ink == b.ink) {
        let colour = match run.first().map(|outline| outline.ink) {
            Some(DrawingInk::Weld) => t.accent,
            // (the plate, seen through a hole)
            Some(DrawingInk::Base) => t.figure_card,
            _ => t.figure_face_left,
        };
        let shapes: Vec<Vec<Pos2>> = run.iter().map(|outline| placed(outline)).collect();
        fill(painter, &shapes, colour, Stroke::new(DIMENSION, t.icon));
    }
    for outline in drawing.outlines.iter().filter(|outline| !outline.closed) {
        if outline.ink == DrawingInk::Hidden {
            painter.extend(Shape::dashed_line(&placed(outline), Stroke::new(THIN, t.icon), 2.0, 2.0));
        } else {
            painter.add(Shape::line(placed(outline), Stroke::new(THIN, t.icon)));
        }
    }
}

pub(super) fn show(ui: &mut egui::Ui, drawing: &Drawing) {
    let t = &Tokens::get();
    let width = ui.available_width().min(t.form_card_width - t.space_24).max(0.0);
    let font = FontId::proportional(t.font_body);
    let galleys: Vec<_> = drawing.dimensions.iter().map(|dim| ui.painter().layout_no_wrap(dim.text.clone(), font.clone(), t.text)).collect();
    let sizes: Vec<Vec2> = galleys.iter().map(|galley| galley.size()).collect();
    let Some(laid) = lay(drawing, &sizes, width) else { return };
    let (field, response) = ui.allocate_exact_size(vec2(ui.available_width().max(width), laid.height), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), tr_by_id("ui.weld_part.sketch")));
    if !ui.is_rect_visible(field) {
        return;
    }
    let rect = Rect::from_center_size(field.center(), vec2(width, laid.height));
    solidcraft_ui_registry::publish_rect("tool:drawing", rect);
    let painter = ui.painter();
    let move_by = rect.min.to_vec2();
    let at = |p: [f64; 2]| laid.at(p) + move_by;

    for ink in [DrawingInk::Base, DrawingInk::Part, DrawingInk::Weld] {
        let colour = if ink == DrawingInk::Weld { t.accent } else { t.figure_face_left };
        let closed = drawing.outlines.iter().filter(|outline| outline.closed && outline.ink == ink && outline.points.len() > 2);
        let shapes: Vec<Vec<Pos2>> = closed.map(|outline| outline.points.iter().map(|p| at(*p)).collect()).collect();
        fill(painter, &shapes, colour, Stroke::new(OUTLINE, t.icon));
        for outline in drawing.outlines.iter().filter(|outline| !outline.closed) {
            let points: Vec<Pos2> = outline.points.iter().map(|p| at(*p)).collect();
            match (outline.ink, ink) {
                // (a hidden line lies in the part)
                (DrawingInk::Hidden, DrawingInk::Part) => {
                    painter.extend(Shape::dashed_line(&points, Stroke::new(DIMENSION, t.icon), 3.0, 2.5));
                }
                (own, ink) if own == ink => {
                    painter.add(Shape::line(points, Stroke::new(THIN, t.icon)));
                }
                _ => {}
            }
        }
    }

    let texts: Vec<Rect> = laid.texts.iter().map(|text| text.translate(move_by)).collect();
    let (line, thin) = (Stroke::new(DIMENSION, t.text_dim), Stroke::new(THIN, t.text_dim.gamma_multiply(0.7)));
    for (((dim, along), text), galley) in drawing.dimensions.iter().zip(&laid.lines).zip(&texts).zip(galleys) {
        let (a, b) = (at(dim.from), at(dim.to));
        if level(dim) {
            let y = along + rect.top();
            for end in [a, b] {
                upright(painter, end.x, [end.y, y], &texts, thin);
                painter.vline(end.x, (y - TICK)..=(y + TICK), line);
            }
            painter.hline(a.x..=b.x, y, line);
        } else {
            let x = along + rect.left();
            for end in [a, b] {
                painter.hline(end.x..=x, end.y, thin);
                painter.hline((x - TICK)..=(x + TICK), end.y, line);
            }
            painter.vline(x, b.y..=a.y, line);
            // (from its line to its text, which may have moved down)
            painter.line_segment([pos2(x, a.lerp(b, 0.5).y), pos2(text.left() - 1.0, text.center().y)], thin);
        }
        painter.galley(text.min, galley, Color32::PLACEHOLDER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_engine::Session;
    use solidcraft_engine::cmd::{WeldPartAsked, weld_part_outline};

    /// In the narrow panel (220 points) and a wide one, in millimetres and in inches, no text lies on another and none leaves
    /// the field. A text is taken as 7 a letter and 16 high.
    #[test]
    fn a_drawing_keeps_its_texts_apart() {
        let part =
            |kind: &str, size: &str, length: Option<f64>| WeldPartAsked { kind: kind.into(), size: Some(size.into()), length, ..Default::default() };
        let parts = [
            part("stud_fd", "M8", Some(20.0)),
            part("stud_fd", "M8", Some(100.0)),
            part("stud_pt", "M3", Some(6.0)),
            part("stud_collar", "M8", None),
            part("nut_flanged", "M8", None),
            part("nut_hexagon", "M8", None),
            part("earth_tab", "6.3", None),
        ];
        for units in ["mm", "in"] {
            let mut s = Session::default();
            s.doc_mut().units = units.into();
            for asked in &parts {
                let drawing = crate::weld_part_sketch::drawing(&s.doc, &weld_part_outline(asked).unwrap());
                let sizes: Vec<Vec2> = drawing.dimensions.iter().map(|dim| vec2(7.0 * dim.text.chars().count() as f32, 16.0)).collect();
                for width in [220.0, 300.0] {
                    let laid = lay(&drawing, &sizes, width).unwrap();
                    let field = Rect::from_min_size(Pos2::ZERO, vec2(width, laid.height)).expand(0.01);
                    for (i, text) in laid.texts.iter().enumerate() {
                        assert!(field.contains_rect(*text), "{asked:?} {width}: {text:?}");
                        let on = laid.texts.iter().skip(i + 1).find(|other| other.shrink(0.01).intersects(*text));
                        assert!(on.is_none(), "{asked:?} {width}: {text:?} on {on:?}");
                    }
                }
            }
        }
        assert!(lay(&Drawing::default(), &[], 220.0).is_none());
    }
}
