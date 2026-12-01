//! SolidCraft's own Preferences specimens: figures drawn from SolidCraft's content (the autosave
//! interval, the agent pointer) with the kit's painters, and the Appearance page's, which are the
//! kit's ([`ui_kit::prefs_appearance_figures`]). Every colour and metric comes from tokens.
use crate::ui_kit::{self, BackingTooltipExt as _, dimension};
use egui::{FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use solidcraft_theme::{ColorVision, Tokens};

/// The interface scale's live preview: a field, OK and a feature row, at `scale` (the kit's,
/// [`ui_kit::prefs_appearance_figures::scale_specimen`]).
pub(crate) fn scale_specimen(ui: &mut Ui, scale: f32) {
    ui_kit::prefs_appearance_figures::scale_specimen(ui, scale);
}

/// The status colours (selected, warning, error, done) as chips, in colour vision `mode` (the
/// kit's).
pub(crate) fn status_palette_sample(ui: &mut Ui, mode: ColorVision) {
    ui_kit::prefs_appearance_figures::status_palette_sample(ui, mode);
}

// The names under the Colour vision sample (message ids), one per figure of
// `ui_kit::paint_colour_vision`, for the tests.
#[cfg(test)]
pub(crate) use ui_kit::prefs_appearance_figures::COLOUR_VISION_SAMPLE;

/// The Colour vision sample (#778) in the colours of `t` (the kit's).
pub(crate) fn colour_vision_sample(ui: &mut Ui, t: &Tokens) {
    ui_kit::prefs_appearance_figures::colour_vision_sample(ui, t);
}

/// An illustrative half-hour of autosave marks, using the actual configured interval.
pub(crate) fn autosave_timeline(ui: &mut Ui, minutes: f64) {
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), t.space_24 + t.space_12 + t.space_2), Sense::hover());
    let line = r;
    let page = ui_kit::settings_page_active(ui);
    if page {
        solidcraft_ui_registry::publish_rect("prefs:autosave_timeline", r);
    }
    ui.painter().hline(line.x_range(), r.top() + t.space_10, Stroke::new(2.0, t.dialog_rule));
    if minutes.is_finite() && minutes > 0.0 {
        let ticks = (30.0 / minutes).floor().clamp(0.0, 60.0) as u32;
        for i in 0..=ticks {
            let x = line.right() - line.width() * (f64::from(i) * minutes / 30.0) as f32;
            ui.painter().vline(x, r.top() + t.space_4..=r.top() + t.space_16, Stroke::new(2.0, t.form_primary));
        }
    }
    for (share, key) in [(0.0, "prefs.timeline_half_hour"), (0.5, "prefs.timeline_quarter_hour"), (1.0, "prefs.timeline_now")] {
        if page && share == 0.5 {
            continue;
        }
        ui.painter().text(
            pos2(line.left() + line.width() * share, r.top() + t.space_24),
            if share == 0.0 {
                egui::Align2::LEFT_TOP
            } else if share == 1.0 {
                egui::Align2::RIGHT_TOP
            } else {
                egui::Align2::CENTER_TOP
            },
            solidcraft_ui_text::tr_by_id(key),
            FontId::proportional(t.font_small),
            t.form_dim,
        );
    }
}

/// A static preview reuses the real agent cursor artwork; it never animates or requests frames.
pub(crate) fn pointer_preview(ui: &mut Ui, visible: bool, speed: &str, follows_camera: bool) {
    let t = Tokens::get();
    let width = dimension(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.space_24 * 3.0 + t.space_16), Sense::hover());
    ui.painter().rect(rect, t.radius_lg, t.viewport_top, Stroke::new(1.0, t.dialog_rule), egui::StrokeKind::Inside);
    let path = [pos2(rect.left() + t.space_24, rect.center().y), rect.center(), pos2(rect.right() - t.space_24 * 2.0, rect.center().y - t.space_12)];
    ui.painter().extend(egui::Shape::dashed_line(&path, Stroke::new(1.0, t.control_border), t.space_3, t.space_4));
    for point in path {
        ui.painter().circle_filled(point, t.space_3, t.control_border);
    }
    if visible {
        ui_kit::icons::glyphs::pointer(&ui.painter().with_clip_rect(rect.shrink(t.space_4)), path.get(1).copied().unwrap_or(rect.center()));
    }
    let caption = if visible { tr!("ai.prefs.pointer_preview_speed", speed = speed) } else { tr!("ai.prefs.pointer_preview_hidden").to_owned() };
    let caption_rect = Rect::from_min_max(rect.min + vec2(t.space_8, t.space_4), pos2(rect.right() - t.space_8, rect.top() + t.space_24));
    ui_kit::paint_text(ui, caption_rect, &caption, FontId::proportional(t.font_small), t.form_dim, false);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &caption));
    response.backing_on_hover_text(solidcraft_ui_text::tr_by_id(if follows_camera {
        "ai.prefs.follow_camera_on"
    } else {
        "ai.prefs.follow_camera_off"
    }));
}
