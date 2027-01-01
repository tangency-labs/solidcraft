//! Host rendering for the analytical weld dimension diagram and appearance specimens.
use crate::tool_form::{Field, render};
use crate::ui_kit as kit;
use crate::weld_figures::paint_size_figure;
use cad_geom::det::DetMath;
use egui::{FontId, Rect, RichText, Sense, TextFormat, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::weld::SizeSection;

/// A row's label: what the value is in words, then (for a size) the letter the sketch shows.
fn row_label(ui: &Ui, t: &Tokens, words: &str, letter: Option<&str>, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.append(
        solidcraft_ui_text::tr_label(words),
        0.0,
        TextFormat { font_id: FontId::proportional(t.font_label), color: t.form_ink, ..Default::default() },
    );
    if let Some(letter) = letter {
        job.append(
            solidcraft_ui_text::tr_by_id(&format!("ui.weld.dim.{letter}")),
            t.space_4,
            TextFormat { font_id: FontId::monospace(t.font_label), color: t.form_ink, italics: true, ..Default::default() },
        );
    }
    ui.painter().layout_job(job)
}

/// The sketch on top when there is one, then one row per value: its label on the left, its box
/// and its unit in one column on the right, so the numbers line up under each other.
pub(super) fn size(ui: &mut Ui, section: SizeSection<'_>) {
    let t = &Tokens::get();
    let SizeSection { sketch, mut rows, focus: focus_dimension, reveal } = section;
    // only the Size section (the one with the sketch) publishes its geometry
    let sketched = sketch.is_some();
    let width = ui.available_width().max(0.0);
    let figure_width = if sketched { width.min(t.form_card_width - t.space_24).max(0.0) } else { 0.0 };
    let figure_height = figure_width * 120.0 / 176.0;
    let units: Vec<_> =
        rows.iter().map(|row| ui.painter().layout_no_wrap(row.unit.to_owned(), FontId::proportional(t.font_body), t.form_dim)).collect();
    let unit_width = units.iter().map(|unit| unit.size().x).fold(0.0, f32::max);
    let box_width = (t.form_label_width + t.space_24).min(width * 0.4);
    let label_width = (width - box_width - unit_width - 2.0 * t.space_6).max(0.0);
    let labels: Vec<_> = rows.iter().map(|row| row_label(ui, t, row.label, row.letter, label_width)).collect();
    let hints: Vec<_> = rows
        .iter()
        .map(|row| {
            row.hint.map(|id| ui.painter().layout(solidcraft_ui_text::tr_by_id(id).into(), FontId::proportional(t.font_body), t.form_dim, width))
        })
        .collect();
    let row_gap = t.space_6;
    let figure_gap = if sketched && !rows.is_empty() { t.space_8 } else { 0.0 };
    // (where the row starts, its height, the height of its first line) for every row, before
    // anything is drawn: the sketch on top needs to know which box holds the keyboard
    let mut slots = Vec::with_capacity(rows.len());
    let mut rows_height = 0.0;
    for (index, (label, hint)) in labels.iter().zip(&hints).enumerate() {
        let line = t.control_height.max(label.size().y);
        let height = line + hint.as_ref().map_or(0.0, |galley| t.space_2 + galley.size().y);
        if index > 0 {
            rows_height += row_gap;
        }
        slots.push((rows_height, height, line));
        rows_height += height;
    }
    let (body, _) = ui.allocate_exact_size(vec2(width, figure_height + figure_gap + rows_height), Sense::hover());
    if reveal {
        ui.scroll_to_rect(body, Some(egui::Align::Center));
    }
    let column = Rect::from_min_size(pos2(body.left(), body.top() + figure_height + figure_gap), vec2(width, rows_height));
    // (the whole row, its box, the height of its first line)
    let slots: Vec<(Rect, Rect, f32)> = slots
        .into_iter()
        .map(|(offset, height, line)| {
            let row = Rect::from_min_size(pos2(column.left(), column.top() + offset), vec2(width, height));
            let left = (row.right() - unit_width - t.space_6 - box_width).max(row.left());
            let field = Rect::from_min_size(pos2(left, row.top() + (line - t.control_height) / 2.0), vec2(box_width, t.control_height));
            (row, field, line)
        })
        .collect();
    if let Some((figure, mut geometry)) = sketch {
        solidcraft_ui_registry::publish_rect("weld:size:content", body);
        // the size being typed (or about to be) is drawn stronger in the sketch
        let typing = ui
            .memory(|memory| memory.focused())
            .and_then(|id| ui.ctx().read_response(id))
            .filter(|response| response.layer_id == ui.layer_id())
            .map(|response| response.rect.center());
        geometry.highlight = (*focus_dimension).or_else(|| {
            let at = typing?;
            rows.iter().zip(&slots).find(|(_, (_, field, _))| field.contains(at)).and_then(|(row, _)| row.letter)
        });
        let area = Rect::from_min_size(pos2(body.center().x - figure_width / 2.0, body.top()), vec2(figure_width, figure_height));
        let mut figure_ui = super::groups::region(ui, area, "figure");
        let painted = paint_size_figure(&mut figure_ui, t, figure, &geometry, figure_width);
        solidcraft_ui_registry::publish_rect("weld:size:figure", painted.response.rect);
        if let Some(letter) = painted.focus {
            *focus_dimension = Some(letter);
        }
        solidcraft_ui_registry::publish_rect("weld:size:column", column);
    }
    for (index, (row, (rect, field, line))) in rows.iter_mut().zip(slots.iter().copied()).enumerate() {
        // the label: a click on it goes to its box, like a click on its letter in the sketch
        let label_rect = Rect::from_min_max(rect.min, pos2((field.left() - t.space_6).max(rect.left()), rect.top() + line));
        let named = ui.interact(label_rect, ui.make_persistent_id(("size_label", row.name)), Sense::click());
        named.widget_info(|| {
            let name = row.letter.map_or_else(|| row.label.to_owned(), |letter| format!("{} {letter}", row.label));
            egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), name)
        });
        if named.clicked() {
            *focus_dimension = Some(row.name);
        }
        if let Some(label) = labels.get(index) {
            ui.painter().galley(pos2(rect.left(), rect.top() + (line - label.size().y) / 2.0), label.clone(), t.form_ink);
        }
        let mut field_ui = super::groups::region(ui, field, row.name);
        let focus = *focus_dimension == Some(row.name);
        render(
            &mut field_ui,
            [Field::accessory(
                row.name,
                crate::tool_form::Accessory::Dimension { label: None, value: &mut *row.value, placeholder: row.placeholder, unit: "", focus },
            )],
        );
        if focus {
            *focus_dimension = None;
        }
        if let Some(unit) = units.get(index) {
            ui.painter().galley(pos2(field.right() + t.space_6, field.center().y - unit.size().y / 2.0), unit.clone(), t.form_dim);
        }
        if let Some(hint) = hints.get(index).and_then(Option::as_ref) {
            ui.painter().galley(pos2(rect.left(), rect.top() + line + t.space_2), hint.clone(), t.form_dim);
        }
        if sketched {
            solidcraft_ui_registry::publish_rect(&format!("weld:size:input:{index}"), field);
            solidcraft_ui_registry::publish_rect(&format!("weld:size:row:{index}"), rect);
        }
    }
}

fn texture(ui: &mut Ui, texture: Option<usize>, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(t.form_label_width + t.space_24 * 2.0 + t.space_2, t.control_height - t.space_2), Sense::hover());
    let bead = rect.shrink2(vec2(t.space_2, t.space_3));
    if texture.is_none() {
        // The board deliberately reserves an unfilled slot when its look is undecided.
        let stroke = t.control_border_stroke(t.accent);
        ui.painter().extend(kit::dashed_line(&[bead.left_top(), bead.right_top()], ui.clip_rect(), stroke, t.space_4, t.space_3));
        ui.painter().extend(kit::dashed_line(&[bead.left_bottom(), bead.right_bottom()], ui.clip_rect(), stroke, t.space_4, t.space_3));
        ui.painter().line_segment([bead.left_top(), bead.left_bottom()], stroke);
        ui.painter().line_segment([bead.right_top(), bead.right_bottom()], stroke);
        return;
    }
    ui.painter().rect_filled(bead, bead.height() / 2.0, t.accent);
    ui.painter().rect_stroke(bead, bead.height() / 2.0, t.control_border_stroke(t.icon), egui::StrokeKind::Inside);
    let step = match texture.unwrap_or(0) {
        1 => t.space_8 + t.space_2,
        2 => t.space_14,
        3 => t.space_6,
        4 => t.space_6,
        _ => t.space_6 + t.space_2 / 2.0,
    };
    let mut x = bead.left() + t.space_6;
    while x < bead.right() - t.space_6 {
        let points = (0..=8)
            .map(|i| {
                let phase = i as f32 / 8.0;
                pos2(
                    x + if texture == Some(3) { 0.0 } else { (phase * std::f32::consts::PI).det_sin() * t.space_3 },
                    bead.top() + t.space_2 + phase * (bead.height() - t.space_4),
                )
            })
            .collect();
        ui.painter().add(egui::Shape::line(points, egui::Stroke::new(1.0, t.on_accent.gamma_multiply(0.6))));
        x += step;
    }
    if texture == Some(5) {
        ui.painter().circle(
            Rect::from_min_size(bead.max - vec2(t.space_16, bead.height()), vec2(t.space_16, bead.height())).center(),
            t.space_4,
            t.dialog_body,
            t.control_border_stroke(t.icon),
        );
    }
}

pub(super) fn spot_looks(ui: &mut Ui, labels: &[&str], selected: &mut usize, off: &[usize]) {
    let t = &Tokens::get();
    for (row, items) in labels.chunks(3).enumerate() {
        let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 3.0 + t.space_10), Sense::hover());
        let width = (band.width() - 2.0 * t.space_6) / 3.0;
        for (column, text) in items.iter().enumerate() {
            let index = row * 3 + column;
            let rect = Rect::from_min_size(band.min + vec2(column as f32 * (width + t.space_6), 0.0), vec2(width, band.height()));
            let mut slot = super::groups::region(ui, rect, index);
            if off.contains(&index) {
                slot.disable();
            }
            let response =
                kit::button_at(&mut slot, "specimen", rect, "", if *selected == index { kit::Button::SmallSelected } else { kit::Button::Normal });
            solidcraft_ui_registry::publish_rect(&format!("weld:look:{index}"), response.rect);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, slot.is_enabled(), *selected == index, *text));
            let thumb = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + t.space_4 + (t.control_height * 2.0 - t.space_2) / 2.0),
                vec2(t.control_height * 3.0, t.control_height * 2.0 - t.space_2),
            );
            // (painted by the slot, which fades what is off)
            spot_thumbnail(&slot, thumb, index, t);
            let galley = slot.painter().layout((*text).into(), FontId::proportional(t.font_caption), t.form_ink, rect.width() - t.space_8);
            slot.painter().galley(pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - t.space_6 - galley.size().y), galley, t.form_ink);
            if response.clicked() {
                *selected = index;
            }
        }
    }
}

/// A weld symbol's reference line, drawn between the two sides' fields: the arrow at its left end,
/// down to the joint, the tail's fork at its right, and the identification line dashed below or
/// above it (`dashed_below`). A standard may draw half an arrowhead (`half_arrow`) and no `tail`.
pub(super) fn reference_line(ui: &mut Ui, dashed_below: Option<bool>, half_arrow: bool, tail: bool) {
    let t = &Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 2.0), Sense::hover());
    if rect.width() <= t.space_24 * 4.0 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let stroke = egui::Stroke::new(t.space_2 * 0.75, t.form_ink);
    let y = rect.center().y;
    let (left, right) = (rect.left() + t.space_24 * 1.5, rect.right() - t.space_24);
    painter.line_segment([pos2(left, y), pos2(right, y)], stroke);
    // the arrow, down to the joint
    let tip = pos2(rect.left() + t.space_4, rect.bottom() - t.space_2);
    painter.line_segment([pos2(left, y), tip], stroke);
    let back = vec2(left - tip.x, y - tip.y).normalized() * t.space_8;
    let across = vec2(-back.y, back.x) * 0.4;
    let behind = if half_arrow { egui::Vec2::ZERO } else { across };
    painter.add(egui::Shape::convex_polygon(vec![tip, tip + back + across, tip + back - behind], t.form_ink, egui::Stroke::NONE));
    // the tail, where the standard has one
    for up in [-1.0, 1.0].into_iter().filter(|_| tail) {
        painter.line_segment([pos2(right, y), pos2(right + t.space_12, y + up * t.space_8)], stroke);
    }
    if let Some(below) = dashed_below {
        let off = if below { t.space_6 } else { -t.space_6 };
        painter.extend(egui::Shape::dashed_line(&[pos2(left, y + off), pos2(right, y + off)], stroke, t.space_8, t.space_4));
    }
}

pub(super) fn texture_row(ui: &mut Ui, label: &str, pattern: Option<usize>, note: &str) {
    use crate::tool_form::{Content, Report};
    let t = &Tokens::get();
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(t.form_label_width + t.space_6, t.control_height),
            egui::Label::new(RichText::new(label).size(t.font_body).color(t.form_dim)),
        );
        texture(ui, pattern, t);
        let notes = [Report::Note("ui.weld.from_process".to_owned(), note.to_owned())];
        render(ui, [Field::content("texture_notes", Content::Report(&notes))]);
    });
}
/// These are the board's six section illustrations, not new icon assets.
fn spot_thumbnail(ui: &Ui, rect: Rect, index: usize, t: &Tokens) {
    let scale = rect.width() / 84.0;
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
    let outline = egui::Stroke::new(1.2 * scale, t.icon);
    ui.painter().rect(Rect::from_min_max(at(6.0, 18.0), at(78.0, 36.0)), t.space_2, t.figure_face_left, outline, egui::StrokeKind::Inside);
    let cap = |left: f32, right: f32, y: f32, control_y: f32, fill| {
        let mut points: Vec<_> = (0..=16)
            .map(|i| {
                let q = i as f32 / 16.0;
                at(left + (right - left) * q, (1.0 - q).det_powi(2) * y + 2.0 * (1.0 - q) * q * control_y + q.det_powi(2) * y)
            })
            .collect();
        points.push(at(left, y));
        ui.painter().add(egui::Shape::convex_polygon(points, fill, outline));
    };
    if matches!(index, 0 | 2 | 3) {
        cap(31.0, 53.0, 18.0, 13.0, t.accent);
        cap(31.0, 53.0, 36.0, 41.0, t.accent);
    }
    match index {
        1 | 2 => {
            ui.painter().circle(at(42.0, 27.0), if index == 1 { 12.0 } else { 6.0 } * scale, t.accent, outline);
        }
        3 => {
            ui.painter().rect(Rect::from_min_max(at(39.5, 18.0), at(44.5, 36.0)), 0, t.accent, outline, egui::StrokeKind::Inside);
        }
        4 => {
            // Concave-ended pin: each strip is convex, so the tessellator never fills a concavity.
            let mut top = Vec::new();
            let mut bottom = Vec::new();
            for i in 0..=16 {
                let q = i as f32 / 16.0;
                top.push(at(37.0 + q * 10.0, 18.0 + 10.0 * q * (1.0 - q)));
                bottom.push(at(37.0 + q * 10.0, 36.0 - 10.0 * q * (1.0 - q)));
            }
            for (a, b) in top.windows(2).zip(bottom.windows(2)) {
                ui.painter().add(egui::Shape::convex_polygon(vec![a[0], a[1], b[1], b[0]], t.accent, egui::Stroke::NONE));
            }
            ui.painter().add(egui::Shape::line(top, outline));
            ui.painter().add(egui::Shape::line(bottom, outline));
            ui.painter().line_segment([at(37.0, 18.0), at(37.0, 36.0)], outline);
            ui.painter().line_segment([at(47.0, 18.0), at(47.0, 36.0)], outline);
        }
        5 => cap(30.0, 54.0, 18.0, 28.0, t.figure_face_top),
        _ => {}
    }
}
