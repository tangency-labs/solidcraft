//! Host rendering for the analytical weld dimension diagram and appearance specimens.
use crate::tool_form::{Field, render};
use crate::ui_kit as kit;
use crate::weld_figures::paint_size_figure;
use egui::{Align, FontId, Layout, Rect, RichText, Sense, Ui, pos2, vec2};
use solidcraft_panel_layout::form::weld::SizeSection;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id as tr;
pub(super) fn size(ui: &mut Ui, section: SizeSection<'_>) {
    let t = &Tokens::get();
    let SizeSection { figure, geometry: figure_state, mut rows, focus: focus_dimension, selected } = section;
    // the figure takes at most 42% of the row, so a size box in a narrow panel still shows a
    // number with its decimals (weld playground)
    let fw = (2.0 * t.form_label_width + t.space_24).min(ui.available_width() * 0.42);
    let column_width = (ui.available_width() - fw - t.space_12).max(0.0);
    let row_gap = t.space_6 + t.space_2 / 2.0;
    let hints: Vec<_> = rows
        .iter()
        .map(|row| row.hint.map(|id| ui.painter().layout(tr(id).into(), FontId::proportional(t.font_small), t.form_dim, column_width)))
        .collect();
    let heights: Vec<_> = hints.iter().map(|hint| t.control_height + hint.as_ref().map_or(0.0, |g| t.space_2 + g.size().y)).collect();
    let fields_height = heights.iter().sum::<f32>() + row_gap * rows.len().saturating_sub(1) as f32;
    let figure_height = fw * 120.0 / 176.0;
    let (body, _) = ui.allocate_exact_size(vec2(ui.available_width(), figure_height.max(fields_height)), Sense::hover());
    solidcraft_ui_registry::publish_rect("weld:size:content", body);
    let fr = Rect::from_min_size(pos2(body.left(), body.center().y - figure_height / 2.0), vec2(fw, figure_height));
    let mut figure_ui = super::groups::region(ui, fr, "figure");
    let painted = paint_size_figure(&mut figure_ui, t, figure, &figure_state, fw);
    solidcraft_ui_registry::publish_rect("weld:size:figure", painted.response.rect);
    if let Some(letter) = painted.focus {
        *focus_dimension = Some(letter);
        *selected = Some(letter);
    }
    let column = Rect::from_min_size(pos2(fr.right() + t.space_12, body.center().y - fields_height / 2.0), vec2(column_width, fields_height));
    solidcraft_ui_registry::publish_rect("weld:size:column", column);
    let mut y = column.top();
    for (index, row) in rows.iter_mut().enumerate() {
        let height = heights.get(index).copied().unwrap_or(t.control_height);
        let rect = Rect::from_min_size(pos2(column.left(), y), vec2(column_width, height));
        let label_width = t.space_24 + t.space_16 + t.space_6;
        let mut letter = super::groups::region(ui, Rect::from_min_size(rect.min, vec2(label_width, t.control_height)), ("letter", row.name));
        letter.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.label(
                RichText::new(solidcraft_ui_text::tr_by_id(&format!("ui.weld.dim.{}", row.name)))
                    .font(FontId::monospace(t.font_body))
                    .italics()
                    .color(t.form_dim),
            );
        });
        let field = Rect::from_min_max(pos2(rect.left() + label_width + t.space_6, y), pos2(rect.right(), y + t.control_height));
        let mut field_ui = super::groups::region(ui, field, row.name);
        let focus = *focus_dimension == Some(row.name);
        render(
            &mut field_ui,
            [Field::accessory(
                row.name,
                crate::tool_form::Accessory::Dimension {
                    label: None,
                    value: row.value,
                    placeholder: "",
                    unit: if row.name == "n" { tr!("ui.weld.unit.count") } else { tr!("ui.weld.mm") },
                    focus,
                },
            )],
        );
        solidcraft_ui_registry::publish_rect(&format!("weld:size:input:{index}"), field);
        if focus {
            *focus_dimension = None;
        }
        if let Some(galley) = hints.get(index).and_then(Option::as_ref) {
            ui.painter().galley(pos2(rect.left(), y + t.control_height + t.space_2), galley.clone(), t.form_dim);
        }
        solidcraft_ui_registry::publish_rect(&format!("weld:size:row:{index}"), rect);
        y += height + row_gap;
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
                    x + if texture == Some(3) { 0.0 } else { (phase * std::f32::consts::PI).sin() * t.space_3 },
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

pub(super) fn spot_looks(ui: &mut Ui, labels: &[&str], selected: &mut usize) {
    let t = &Tokens::get();
    for (row, items) in labels.chunks(3).enumerate() {
        let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 3.0 + t.space_10), Sense::hover());
        let width = (band.width() - 2.0 * t.space_6) / 3.0;
        for (column, text) in items.iter().enumerate() {
            let index = row * 3 + column;
            let rect = Rect::from_min_size(band.min + vec2(column as f32 * (width + t.space_6), 0.0), vec2(width, band.height()));
            let mut slot = super::groups::region(ui, rect, index);
            let response =
                kit::button_at(&mut slot, "specimen", rect, "", if *selected == index { kit::Button::SmallSelected } else { kit::Button::Normal });
            solidcraft_ui_registry::publish_rect(&format!("weld:look:{index}"), response.rect);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), *selected == index, *text));
            let thumb = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + t.space_4 + (t.control_height * 2.0 - t.space_2) / 2.0),
                vec2(t.control_height * 3.0, t.control_height * 2.0 - t.space_2),
            );
            spot_thumbnail(ui, thumb, index, t);
            let galley = ui.painter().layout((*text).into(), FontId::proportional(t.font_caption), t.form_ink, rect.width() - t.space_8);
            ui.painter().galley(pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - t.space_6 - galley.size().y), galley, t.form_ink);
            if response.clicked() {
                *selected = index;
            }
        }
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
                at(left + (right - left) * q, (1.0 - q).powi(2) * y + 2.0 * (1.0 - q) * q * control_y + q.powi(2) * y)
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
