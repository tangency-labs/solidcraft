//! The Appearance page's specimens, the defaults of its hooks: the interface scale's live preview
//! (a field, OK and a feature row), the status colours and what the colour vision modes recolour,
//! drawn with the kit's painters. Every colour and metric comes from tokens.
use egui::{FontId, Rect, Sense, Ui, pos2, vec2};
use solidcraft_theme::{ColorVision, Tokens};

/// The interface scale's live preview: a field, OK and a feature row, at `scale`.
pub fn scale_specimen(ui: &mut Ui, scale: f32) {
    let t = Tokens::get();
    let scale = if scale.is_finite() { scale.clamp(0.5, 2.5) / ui.ctx().zoom_factor().max(0.5) } else { 1.0 };
    let (r, _) = ui.allocate_exact_size(vec2(crate::dimension(ui.available_width()), t.space_24 * 4.0 + t.space_16), Sense::hover());
    t.container_rect(ui.painter(), r, t.radius_lg, t.control_fill, t.dialog_rule);
    let p = ui.painter().with_clip_rect(r.shrink(t.space_8));
    let font = FontId::proportional(t.font_label * scale);
    p.text(
        r.right_top() + vec2(-t.space_8, t.space_8),
        egui::Align2::RIGHT_TOP,
        solidcraft_ui_text::tr_by_id("prefs.live_preview").to_uppercase(),
        FontId::proportional(t.font_micro),
        t.form_dim,
    );
    let origin = r.min + vec2(t.space_10, t.space_24);
    let line_h = t.control_height * scale;
    let distance = solidcraft_ui_text::tr_label("Distance");
    let label = p.layout_no_wrap(distance.to_owned(), font.clone(), t.form_dim);
    p.galley(origin + vec2(0.0, (line_h - label.size().y) / 2.0 - egui::galley_cap_ink_rise(&p, &label)), label.clone(), t.form_dim);
    let field = Rect::from_min_size(origin + vec2(label.size().x + t.space_8 * scale, 0.0), vec2((t.form_label_width + t.space_6) * scale, line_h));
    p.rect(field, t.control_radius, t.input_fill(), t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    if let Some(bevel) = t.borders.bevel {
        bevel.paint(&p, field, t.control_radius, true, true);
    }
    crate::centred_text(&p, field, "12.50", FontId::monospace(t.font_body * scale), t.form_ink);
    let button = Rect::from_min_size(field.right_top() + vec2(t.space_8 * scale, 0.0), vec2(t.space_24 * 1.5 * scale, line_h));
    p.rect_filled(button, t.control_radius, if t.borders.bevel.is_some() { t.control_fill } else { t.form_primary });
    if let Some(bevel) = t.borders.bevel {
        bevel.paint(&p, button, t.control_radius, false, true);
    }
    crate::centred_text(
        &p,
        button,
        solidcraft_ui_text::tr_label("OK"),
        crate::type_face::semibold(t.font_label * scale),
        if t.borders.bevel.is_some() { t.form_ink } else { t.on_accent },
    );
    let feature = Rect::from_min_size(origin + vec2(0.0, line_h + t.space_8 * scale), vec2(r.width() - t.space_10 * 2.0, line_h));
    p.rect_filled(feature, t.control_radius, t.selected_bg);
    let icon = Rect::from_center_size(pos2(feature.left() + t.space_16 * scale, feature.center().y), vec2(t.space_16, t.space_16) * scale);
    crate::icons::paint_icon(&p, icon, "extrude", 1.0);
    crate::paint_anchored(
        &p,
        pos2(icon.right() + t.space_6 * scale, feature.center().y),
        egui::Align2::LEFT_CENTER,
        "Extrude1",
        crate::type_face::semibold(t.font_label * scale),
        t.selected_ink,
    );
    crate::paint_anchored(&p, feature.right_center() - vec2(t.space_8, 0.0), egui::Align2::RIGHT_CENTER, "12.5 mm", font, t.selected_ink);
}

/// The status colours (selected, warning, error, done) as chips, in colour vision `mode`.
pub fn status_palette_sample(ui: &mut Ui, mode: ColorVision) {
    if crate::settings_search::suppress_chrome(ui) {
        return;
    }
    let t = Tokens::get();
    let colours = Tokens::themed(solidcraft_theme::is_dark(), mode);
    ui.horizontal_wrapped(|ui| {
        for (label, icon, fill) in [
            ("prefs.status_selected", "finish", colours.form_primary),
            ("prefs.status_warning", "warning", colours.warning),
            ("prefs.status_error", "close", colours.error),
            ("prefs.status_done", "finish", colours.form_success),
        ] {
            let ink = if solidcraft_theme::contrast_ratio(t.on_accent, fill) >= 4.5 { t.on_accent } else { t.tab_on_fill_dark };
            let label = solidcraft_ui_text::tr_by_id(label);
            let galley = ui.painter().layout_no_wrap(label.to_owned(), crate::type_face::semibold(t.font_small), ink);
            let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + t.space_24 + t.space_16, t.space_24), Sense::hover());
            solidcraft_ui_registry::publish_rect(&format!("prefs:status_sample:{label}"), r);
            ui.painter().rect_filled(r, t.radius_xl, fill);
            crate::icons::paint_ink(
                ui.painter(),
                Rect::from_center_size(pos2(r.left() + t.space_12, r.center().y), vec2(t.space_12, t.space_12)),
                icon,
                ink,
            );
            let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
            ui.painter().galley(pos2(r.left() + t.space_24, r.center().y - galley.size().y / 2.0 - rise), galley, ink);
        }
    });
}

/// The names under the Colour vision sample (message ids), one per figure of
/// [`crate::paint_colour_vision`].
pub const COLOUR_VISION_SAMPLE: [&str; 6] =
    ["ui.colour_vision_fixed", "ui.colour_vision_projected", "ui.axes", "ui.colour_vision_bends", "ui.draft", "ui.colour_vision_failed"];

/// The Colour vision sample (#778): fixed and projected sketch lines, the X and Y axes, bends up
/// and down, Draft Analysis and a failed feature, each drawn as it is where it appears, in the
/// colours of `t` (the page passes the mode being chosen, #7152). The six cells share one
/// responsive, clipped area.
pub fn colour_vision_sample(ui: &mut Ui, t: &Tokens) {
    if crate::settings_search::suppress_chrome(ui) {
        return;
    }
    let count = COLOUR_VISION_SAMPLE.len() as f32;
    let gap = t.space_8.min(crate::dimension(ui.available_width()) / (count - 1.0));
    let width = ((crate::dimension(ui.available_width()) - gap * (count - 1.0)) / count).min(t.space_24 * 3.0 + t.space_12);
    let figure_height = t.space_24 + t.space_16 + t.space_4;
    let (area, _) = ui.allocate_exact_size(vec2(width * count + gap * (count - 1.0), figure_height + t.space_3 + t.space_16), Sense::hover());
    solidcraft_ui_registry::publish_rect("prefs:colour_vision_samples", area);
    let p = ui.painter_at(area);
    for (i, name) in COLOUR_VISION_SAMPLE.iter().enumerate() {
        let cell = Rect::from_min_size(area.min + vec2((width + gap) * i as f32, 0.0), vec2(width, figure_height));
        solidcraft_ui_registry::publish_rect(&format!("prefs:colour_vision_sample:{i}"), cell);
        crate::paint_colour_vision(&p, cell, i, t);
        crate::centred_text(
            &p,
            Rect::from_min_size(cell.left_bottom() + vec2(0.0, t.space_3), vec2(cell.width(), t.space_16)),
            solidcraft_ui_text::tr_by_id(name),
            FontId::proportional(t.font_small),
            t.text_dim,
        );
    }
}
