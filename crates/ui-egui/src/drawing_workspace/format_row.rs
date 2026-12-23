//! The text tools of the title block's window (#19010) on one row: bold, italic, underline,
//! strikethrough, superscript and subscript; the colour; the text height; bullets, numbers and the
//! indent; the line spacing; the alignment; and at its end the search that opens Design Info. Each acts
//! on a [`Styled`] as the note's bar does ([`super::note_format`]), so both edit one kind of text.

use egui::{Color32, Painter, Rect, Stroke, pos2, vec2};
use solidcraft_engine::sketch::{List, Rgb, TextAlign};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;

use super::note_format::{SIZE_RANGE_MM, SIZES_MM, SPACING_RANGE, SPACINGS, Styled, Toggle};
use crate::ui_kit::{self, BackingTooltipExt as _};

/// What a tool draws on its button.
#[derive(Clone, Copy)]
enum Glyph {
    Bullets,
    Numbers,
    IndentLess,
    IndentMore,
    Align(TextAlign),
}

/// Four lines of text as `rows` (start and end, as parts of the width), `colour`.
fn lines(painter: &Painter, r: Rect, rows: [(f32, f32); 4], colour: Color32) {
    for (i, (from, to)) in rows.into_iter().enumerate() {
        let y = r.top() + r.height() * (0.14 + 0.24 * i as f32);
        painter.line_segment([pos2(r.left() + r.width() * from, y), pos2(r.left() + r.width() * to, y)], Stroke::new(1.5, colour));
    }
}

fn paint(painter: &Painter, r: Rect, glyph: Glyph, colour: Color32) {
    let row = |i: f32| r.top() + r.height() * (0.2 + 0.3 * i);
    match glyph {
        Glyph::Align(align) => {
            let short = match align {
                TextAlign::Left => (0.0, 0.6),
                TextAlign::Center => (0.2, 0.8),
                TextAlign::Right => (0.4, 1.0),
            };
            lines(painter, r, [(0.0, 1.0), short, (0.0, 1.0), short], colour);
        }
        Glyph::Bullets | Glyph::Numbers => {
            for i in 0..3 {
                let y = row(i as f32);
                if matches!(glyph, Glyph::Bullets) {
                    painter.circle_filled(pos2(r.left() + 1.8, y), 1.8, colour);
                } else {
                    let number = egui::FontId::proportional(r.height() * 0.42);
                    painter.text(pos2(r.left() - 1.0, y), egui::Align2::LEFT_CENTER, i + 1, number, colour);
                }
                painter.line_segment([pos2(r.left() + r.width() * 0.4, y), pos2(r.right(), y)], Stroke::new(1.5, colour));
            }
        }
        Glyph::IndentLess | Glyph::IndentMore => {
            lines(painter, r, [(0.0, 1.0), (0.5, 1.0), (0.5, 1.0), (0.0, 1.0)], colour);
            let (tip, back) = if matches!(glyph, Glyph::IndentMore) { (0.36, 0.08) } else { (0.08, 0.36) };
            let x = |part: f32| r.left() + r.width() * part;
            let y = r.top() + r.height() * 0.5;
            let half = r.height() * 0.15;
            painter.add(egui::Shape::convex_polygon(vec![pos2(x(tip), y), pos2(x(back), y - half), pos2(x(back), y + half)], colour, Stroke::NONE));
        }
    }
}

/// One tool: `glyph` on a square as high as the row, lit while `on`, named `name` when hovered.
fn tool(ui: &mut egui::Ui, on: bool, glyph: Glyph, name: &str, target: &str) -> bool {
    tool_with(ui, on, name, target, |painter, rect, ink| {
        let t = Tokens::get();
        paint(painter, Rect::from_center_size(rect.center(), vec2(t.space_16, t.space_12)), glyph, ink);
    })
}

/// [`tool`] with what `draw` puts on its square, in the ink it is given.
fn tool_with(ui: &mut egui::Ui, on: bool, name: &str, target: &str, draw: impl FnOnce(&Painter, Rect, Color32)) -> bool {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(TOOL_WIDTH, t.control_height), egui::Sense::click());
    crate::scenario::publish_target(target, rect);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, name));
    if on || response.hovered() {
        ui.painter().rect_filled(rect, t.space_4, t.accent.gamma_multiply(if on { 0.25 } else { 0.12 }));
    }
    draw(ui.painter(), rect, if on { t.accent } else { t.form_ink });
    response.backing_on_hover_text(name).clicked()
}

const TOOL_WIDTH: f32 = 26.0;

fn separator(ui: &mut egui::Ui) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(t.space_8, t.control_height), egui::Sense::hover());
    ui.painter().vline(rect.center().x, rect.shrink2(vec2(0.0, t.space_4)).y_range(), Stroke::new(1.0, t.border));
}

/// The row over `styled`. `own` is the text height and alignment the cell itself has, shown where the
/// selection sets none. What Design Info `items` was picked, by its index.
pub(super) fn show(ui: &mut egui::Ui, styled: &mut Styled, own: (f64, TextAlign), items: &[ui_kit::InfoItem<'_>], floor: f32) -> Option<usize> {
    let t = Tokens::get();
    let target = |name: &str| format!("drawing:title_block:format:{name}");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (toggle, name) in [
            (Toggle::Bold, "bold"),
            (Toggle::Italic, "italic"),
            (Toggle::Underline, "underline"),
            (Toggle::Strike, "strike"),
            (Toggle::Super, "super"),
            (Toggle::Sub, "sub"),
        ] {
            let clicked =
                tool_with(ui, styled.is_on(toggle), tr_by_id(&format!("ui.drawing_note.format.{name}")), &target(name), |painter, rect, ink| {
                    let mut mark = egui::text::LayoutJob::default();
                    let format = egui::TextFormat {
                        font_id: if toggle == Toggle::Bold {
                            ui_kit::type_face::bold(t.font_label)
                        } else {
                            egui::FontId::proportional(t.font_label)
                        },
                        color: ink,
                        italics: toggle == Toggle::Italic,
                        underline: if toggle == Toggle::Underline { Stroke::new(1.0, ink) } else { Stroke::NONE },
                        strikethrough: if toggle == Toggle::Strike { Stroke::new(1.0, ink) } else { Stroke::NONE },
                        ..Default::default()
                    };
                    mark.append(tr_by_id(&format!("ui.drawing_note.format.{name}_mark")), 0.0, format);
                    let galley = painter.layout_job(mark);
                    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
                });
            if clicked {
                styled.toggle(toggle);
            }
        }
        separator(ui);
        // The kit's colour field, as the note's bar has. The row has no room for the word beside a selection
        // of several colours: the tip says it.
        let shared = styled.colour();
        let mut rgb = shared.flatten().map_or([0, 0, 0], |Rgb(c)| c);
        let mut tip = tr!("ui.drawing_note.format.colour").to_owned();
        if shared.is_none() {
            tip = format!("{tip}\n{}", tr!("ui.drawing_note.format.mixed"));
        }
        let picked = ui_kit::mixed_color_field(ui, &mut rgb, None, shared.is_none().then_some("")).backing_on_hover_text(tip);
        crate::scenario::publish_target(&target("colour"), picked.rect);
        if picked.changed() {
            // Black is the text's own colour.
            styled.set_colour((rgb != [0, 0, 0]).then_some(Rgb(rgb)));
        }
        separator(ui);
        // A selection of several sizes says so in place of one, as the note's bar does.
        let shared = styled.size();
        let mut size = shared.flatten().unwrap_or(own.0);
        let sized = ui_kit::ValueCombo::new("drawing:title_block:format:size", &SIZES_MM)
            .range(SIZE_RANGE_MM)
            .suffix(" mm")
            .width(84.0)
            .hover(tr!("ui.drawing_note.format.size"))
            .mixed(shared.is_none().then(|| tr!("ui.drawing_note.format.mixed")))
            .show(ui, &mut size);
        if sized.changed() {
            styled.set_size((size != own.0).then_some(size));
        }
        separator(ui);
        let list = styled.paragraph(|p| p.list);
        for (kind, glyph, name) in [(List::Bullet, Glyph::Bullets, "list_bullet"), (List::Number, Glyph::Numbers, "list_number")] {
            let on = list == Some(kind);
            if tool(ui, on, glyph, tr_by_id(&format!("ui.drawing_note.format.{name}")), &target(name)) {
                styled.set_list(if on { List::None } else { kind });
            }
        }
        for (steps, glyph, name) in [(-1, Glyph::IndentLess, "indent_less"), (1, Glyph::IndentMore, "indent_more")] {
            if tool(ui, false, glyph, tr_by_id(&format!("ui.drawing_note.format.{name}")), &target(name)) {
                styled.indent(steps);
            }
        }
        separator(ui);
        let mut spacing = styled.paragraph(|p| p.line_spacing).unwrap_or(1.0);
        let spaced = ui_kit::ValueCombo::new("drawing:title_block:format:spacing", &SPACINGS)
            .range(SPACING_RANGE)
            .suffix("×")
            .width(72.0)
            .hover(tr!("ui.drawing_note.format.spacing"))
            .show(ui, &mut spacing);
        if spaced.changed() {
            styled.set_spacing(spacing);
        }
        separator(ui);
        let shown = styled.paragraph(|p| p.align).map(|align| align.unwrap_or(own.1));
        for (align, id, name) in [
            (TextAlign::Left, "ui.drawing_note.align_left", "align_left"),
            (TextAlign::Center, "ui.drawing_note.align_centre", "align_centre"),
            (TextAlign::Right, "ui.drawing_note.align_right", "align_right"),
        ] {
            if tool(ui, shown == Some(align), Glyph::Align(align), tr_by_id(id), &target(name)) {
                styled.set_align((align != own.1).then_some(align));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui_kit::DesignInfo::new("drawing:title_block:info", items).icon().floor(floor).pick(ui)
        })
        .inner
    })
    .inner
}
