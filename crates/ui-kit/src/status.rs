//! Status heading, constraint meter and a feature's status tooltip; Tokens: font_label, text, text_dim, accent, dialog_rule, sketch_accent, error, spacing.
use crate::BackingTooltipExt as _;
use crate::type_face::RichTextExt as _;
use egui::{RichText, vec2};
use solidcraft_theme::Tokens;

/// Status content for a named card. `key` is the scenario namespace, `fraction` is clamped.
pub struct StatusHeader<'a> {
    pub icon: &'a str,
    pub text: &'a str,
    pub complete: bool,
    pub fraction: f32,
}

/// Card identity, status dot/text and progress meter; use for solver/selection state.
/// Tokens: font_label, text/dim, accent, dialog_rule, sketch_accent, form_icon_size, spacing.
/// Name, status dot/text and meter for a card. Tokens: `font_label, text/dim, accent, dialog_rule, sketch_accent, form_icon_size, space_3/4/6/8/10`.
pub fn status_header(ui: &mut egui::Ui, key: &str, name: &str, status: StatusHeader<'_>) -> egui::Response {
    let fraction = if status.fraction.is_finite() { status.fraction.clamp(0.0, 1.0) } else { 0.0 };
    let t = Tokens::get();
    let response = egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_8 as i8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_4, t.space_4);
            ui.spacing_mut().interact_size.y = t.form_icon_size;
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(t.form_icon_size, t.form_icon_size), egui::Sense::hover());
                crate::icons::paint_icon(ui.painter(), rect, status.icon, f32::from(t.icon.a()) / 255.0);
                ui.add(egui::Label::new(RichText::new(name).semibold().size(t.font_label)).truncate()).backing_on_hover_text(name);
            });
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(t.space_10, t.space_10), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), t.space_10 / 2.0, if status.complete { t.form_ink } else { t.form_primary });
                ui.add(egui::Label::new(RichText::new(status.text).size(t.font_label).color(t.form_dim)).wrap());
            });
            let (meter, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.space_6), egui::Sense::hover());
            ui.painter().rect_filled(meter, t.space_3, t.dialog_rule);
            if fraction > 0.0 {
                ui.painter().rect_filled(egui::Rect::from_min_size(meter.min, vec2(meter.width() * fraction, meter.height())), t.space_3, t.form_ink);
            }
            solidcraft_ui_registry::publish_rect(&format!("{key}:meter"), meter);
            solidcraft_ui_registry::publish_count(&format!("{key}:constrained_fraction"), f64::from(fraction));
        })
        .response;
    t.secondary_hline(ui.painter(), ui.max_rect().x_range(), ui.cursor().top(), t.dialog_rule);
    solidcraft_ui_registry::publish_target(&format!("{key}:status_header"), response.rect);
    response
}

/// Determinate progress bar for a running operation (a download, a file load), full width and
/// `space_6` tall; `fraction` is clamped (non-finite counts as zero). Pair it with a `text_block`
/// that names the step. Tokens: `space_3/6, dialog_rule, accent`.
pub fn progress(ui: &mut egui::Ui, key: &str, fraction: f32) -> egui::Response {
    let t = Tokens::get();
    let fraction = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    let (bar, response) = ui.allocate_exact_size(vec2(ui.available_width().max(0.0), t.space_6), egui::Sense::hover());
    ui.painter().rect_filled(bar, t.space_3, t.dialog_rule);
    if fraction > 0.0 {
        ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height())), t.space_3, t.form_primary);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, ui.is_enabled(), format!("{:.0}%", fraction * 100.0)));
    solidcraft_ui_registry::publish_rect(&format!("dialog:progress:{key}"), bar);
    response
}

/// Steps of a running operation, one row each: a tick for the ones done, a spinner for the one
/// under way and a ring for the ones to come. The three marks share one box the height of the
/// text, centred on its capitals, and one stroke. `detail` (how far the current step is) goes at
/// the end of its row. Pair it with `progress` for the current step. A label cut to fit its row
/// shows in full as a tooltip on hover.
/// Tokens: `font_label, control_height, form_ink/dim/primary, space_2/3/8`.
pub fn steps(ui: &mut egui::Ui, key: &str, labels: &[&str], current: usize, detail: Option<&str>) {
    let t = Tokens::get();
    let mark = t.font_label;
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let snap = |v: f32| (v * ppp).round() / ppp;
    for (i, label) in labels.iter().enumerate() {
        let (row, response) =
            ui.allocate_exact_size(vec2(super::metrics::dimension(ui.available_width()), super::row_height()), egui::Sense::hover());
        let order = i.cmp(&current);
        let (font, ink) = match order {
            std::cmp::Ordering::Equal => (crate::type_face::semibold(t.font_label), t.form_ink),
            std::cmp::Ordering::Less => (egui::FontId::proportional(t.font_label), t.form_ink),
            std::cmp::Ordering::Greater => (egui::FontId::proportional(t.font_label), t.form_dim),
        };
        let text_left = row.left() + mark + t.space_8;
        let mut text_right = row.right();
        if let Some(detail) = detail.filter(|_| i == current) {
            let galley = ui.painter().layout_no_wrap(detail.to_string(), egui::FontId::proportional(t.font_label), t.form_dim);
            let at = egui::pos2(snap(row.right() - galley.size().x), snap(row.center().y - galley.size().y / 2.0));
            if at.x > text_left + t.space_8 {
                text_right = at.x - t.space_8;
                ui.painter().galley(at, galley, t.form_dim);
            }
        }
        let mut job = egui::text::LayoutJob::single_section(label.to_string(), egui::TextFormat::simple(font, ink));
        job.wrap.max_width = (text_right - text_left).max(0.0);
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('\u{2026}');
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let cut = galley.elided;
        let at = egui::pos2(snap(text_left), snap(row.center().y - galley.size().y / 2.0));
        // The mark is centred on the label's capitals (its first glyph's ink), not on the line box.
        let caps = galley
            .rows
            .first()
            .and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y + g.uv_rect.offset.y + g.uv_rect.size.y / 2.0))
            .map_or(row.center().y, |y| at.y + y);
        let slot = egui::Rect::from_center_size(egui::pos2(row.left() + mark / 2.0, caps), vec2(mark, mark));
        let inner = slot.shrink(t.space_3);
        let stroke = egui::Stroke::new(t.space_2, ink);
        let painter = ui.painter();
        match order {
            std::cmp::Ordering::Less => super::checks::paint_check_glyph(painter, slot, false, t.form_ink),
            std::cmp::Ordering::Equal => {
                // Three quarters of a circle turning, the tick's size and stroke: a whole round, never clipped.
                // The tick's stroke is centred on the box's edges, and so is the circle's.
                let radius = inner.height() / 2.0;
                let start = ui.input(|input| input.time) as f32 * std::f32::consts::TAU * 0.8;
                let points: Vec<egui::Pos2> = (0..=24)
                    .map(|k| start + k as f32 / 24.0 * std::f32::consts::TAU * 0.75)
                    .map(|a| inner.center() + radius * vec2(a.cos(), a.sin()))
                    .collect();
                painter.add(egui::Shape::line(points, egui::Stroke::new(stroke.width, t.form_primary)));
                ui.ctx().request_repaint();
            }
            std::cmp::Ordering::Greater => {
                painter.circle_stroke(inner.center(), inner.height() / 2.0, egui::Stroke::new(1.0, t.form_dim));
            }
        }
        ui.painter().with_clip_rect(ui.clip_rect().intersect(row)).galley(at, galley, ink);
        let state = match order {
            std::cmp::Ordering::Less => "done",
            std::cmp::Ordering::Equal => "current",
            std::cmp::Ordering::Greater => "next",
        };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), *label));
        if cut {
            response.on_hover_text(*label);
        }
        solidcraft_ui_registry::publish_rect(&format!("dialog:step:{key}:{i}:{state}"), row);
        solidcraft_ui_registry::publish_rect(&format!("dialog:step_mark:{key}:{i}"), slot);
    }
}

/// Compact completion readout for a strip. The caller owns the result identity.
/// Tokens: font_small, form_ink/success/dim, control_height and space_4.
pub fn completion_text(ui: &mut egui::Ui, label: &str, complete: bool) -> egui::Response {
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    let text = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), t.form_ink);
    let tick_width = if complete { t.space_14 + t.space_4 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + tick_width, t.control_height), egui::Sense::hover());
    if complete {
        super::checks::paint_check_glyph(
            ui.painter(),
            egui::Rect::from_center_size(rect.left_center() + vec2(t.space_14 / 2.0, 0.0), vec2(t.space_14, t.space_14)),
            false,
            t.form_success,
        );
    }
    super::text::paint_text(
        ui,
        egui::Rect::from_min_max(rect.min + vec2(tick_width, 0.0), rect.max),
        label,
        font,
        if complete { t.form_ink } else { t.form_dim },
        false,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label));
    response
}

/// Read-only check row with shared success/warning artwork and token-sized icon.
pub fn check_line(ui: &mut egui::Ui, key: &str, label: &str, warning: bool) -> egui::Response {
    check_status_line(ui, key, label, if warning { CheckStatus::Warning } else { CheckStatus::Ok })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Error,
}

impl CheckStatus {
    /// Plain-text marker for copied check reports.
    pub fn text_marker(self) -> &'static str {
        match self {
            Self::Ok => "✓",
            Self::Warning => "!",
            Self::Error => "×",
        }
    }
}

/// Semantic status glyphs use the same geometry and theme colours in every report.
pub fn check_status_line(ui: &mut egui::Ui, key: &str, label: &str, status: CheckStatus) -> egui::Response {
    let t = Tokens::get();
    let response = ui
        .horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(t.form_icon_size, t.form_icon_size), egui::Sense::hover());
            match status {
                CheckStatus::Ok => super::checks::paint_check_glyph(ui.painter(), rect, false, t.form_success),
                CheckStatus::Warning | CheckStatus::Error => {
                    let ink = if status == CheckStatus::Warning { t.warning } else { t.form_error };
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if status == CheckStatus::Warning { "!" } else { "×" },
                        egui::FontId::proportional(t.font_subtitle),
                        ink,
                    );
                }
            }
            super::text(ui, label, super::Text::Report(key, false));
        })
        .response;
    solidcraft_ui_registry::publish_rect(key, response.rect);
    response
}

/// Single-row render status for a shared Navigation card: name, status, meter and Cancel, within
/// the width the caller's `ui` offers. Cancel and the status always show in full; a long name
/// gives way first (cut with an ellipsis, its full text on hover), then the meter narrows
/// (#11222). Publishes `dialog:progress:KEY`, `KEY:name` with `KEY:name:cut`, and `KEY:cancel`.
/// The caller dispatches Cancel. Tokens: `font_label, form_ink, space_24, control_height`.
pub fn progress_action(ui: &mut egui::Ui, key: &str, name: &str, status: &str, fraction: f32, cancel: &str) -> egui::Response {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        let font = egui::FontId::proportional(t.font_label);
        let measure = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), t.form_ink).size().x.ceil();
        let gap = ui.spacing().item_spacing.x;
        let status_width = measure(ui, status);
        let cancel_width = measure(ui, cancel) + 2.0 * ui.spacing().button_padding.x;
        let (meter_full, meter_min, name_min) = (t.space_24 * 6.0, t.space_24 * 2.0, t.space_24);
        // What the name and the meter share once the status, Cancel and the gaps have their room.
        let shared = (ui.available_width() - status_width - cancel_width - 3.0 * gap).max(0.0);
        let name_natural = measure(ui, name);
        // The name keeps its length while the full meter still fits beside it; past that it is
        // cut, down to `name_min`, and only then does the meter narrow, down to `meter_min`.
        let name_width = name_natural.min((shared - meter_full).max(name_min));
        let meter = (shared - name_width).min(meter_full).max(meter_min);
        let fixed = |ui: &mut egui::Ui, width: f32, add: &dyn Fn(&mut egui::Ui) -> egui::Response| {
            ui.allocate_ui_with_layout(vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), add).inner
        };
        let shown = fixed(ui, name_width, &|ui| super::text(ui, name, super::Text::Inline));
        let cut = name_natural > name_width + 0.5;
        solidcraft_ui_registry::publish_rect(&format!("{key}:name"), shown.rect);
        solidcraft_ui_registry::publish_count(&format!("{key}:name:cut"), f64::from(u8::from(cut)));
        fixed(ui, status_width, &|ui| super::text(ui, status, super::Text::Inline));
        fixed(ui, meter, &|ui| progress(ui, key, fraction));
        // Cancel keeps its whole label whatever room the row has left.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let response = super::button(ui, cancel, super::Button::Normal);
        solidcraft_ui_registry::publish_rect(&format!("{key}:cancel"), response.rect);
        response
    })
    .inner
}

/// What a feature's mark says in a tooltip (#8834), the same wherever the mark shows: lines
/// before the message (its name and type), the error, the warning, then lines after it (the
/// time, a hint). The error is in the error colour so it doesn't read like a warning, and every
/// line wraps instead of being cut off. Parts left empty are not shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusTip {
    pub head: String,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub tail: String,
}

impl StatusTip {
    /// Each part shown, and whether it is the error.
    fn parts(&self) -> impl Iterator<Item = (&str, bool)> {
        let parts =
            [(Some(self.head.as_str()), false), (self.error.as_deref(), true), (self.warning.as_deref(), false), (Some(self.tail.as_str()), false)];
        parts.into_iter().filter_map(|(part, error)| part.filter(|part| !part.is_empty()).map(|part| (part, error)))
    }

    /// The tooltip as plain text, a part a line: what Copy Error Message copies and what a
    /// screen reader is given.
    pub fn plain(&self) -> String {
        self.parts().map(|(part, _)| part).collect::<Vec<_>>().join("\n")
    }

    /// Paints the tooltip's body, at most a tooltip wide.
    pub fn show(&self, ui: &mut egui::Ui) {
        let t = Tokens::get();
        ui.set_max_width(ui.spacing().tooltip_width);
        for (part, error) in self.parts() {
            let text = if error { RichText::new(part).color(t.error) } else { RichText::new(part) };
            ui.add(egui::Label::new(text).wrap());
        }
    }
}
