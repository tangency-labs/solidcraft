//! Shared rendering for time series, keyframes and playback controls.
use crate::ui_kit::BackingTooltipExt as _;
use egui::{Align2, FontId, Rect, Sense, Stroke, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::Transport;

fn short(v: f64, range: f64) -> String {
    let a = v.abs();
    if a == 0.0 || (a < 0.001 && a < 1e-9 * range) {
        "0.000".to_owned()
    } else if a < 0.001 {
        format!("{v:.2e}")
    } else if a >= 1000.0 {
        format!("{v:.0}")
    } else if a >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

/// The value of a line at step `at` (linear between samples; `None` outside it).
pub fn value_at(xs: &[f64], ys: &[f64], at: f64) -> Option<f64> {
    let k = xs.iter().position(|x| *x >= at)?;
    let (x1, y1) = (*xs.get(k)?, *ys.get(k)?);
    if k == 0 || x1 <= at {
        return Some(y1);
    }
    let (x0, y0) = (*xs.get(k - 1)?, *ys.get(k - 1)?);
    Some(y0 + (y1 - y0) * (at - x0) / (x1 - x0).max(1e-12))
}

/// A line chart of `ys` over study steps `xs` (0…`total`), with the step shown as a cursor and
/// `bands` (step ranges where parts collide) shaded. Returns the step clicked or dragged to.
pub(super) fn chart(ui: &mut egui::Ui, xs: &[f64], ys: &[f64], unit: &str, total: u32, now: f64, bands: &[[f64; 2]], t: &Tokens) -> Option<f64> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().clamp(1.0, 300.0), 120.0), Sense::click_and_drag());
    crate::scenario::publish_rect("motion:chart", r);
    let p = ui.painter_at(r);
    p.rect(r, t.radius_sm.saturating_sub(1), t.field, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let plot = Rect::from_min_max(r.min + vec2(6.0, 16.0), r.max - vec2(6.0, 16.0));
    let total = f64::from(total.max(1));
    let x = |s: f64| plot.left() + plot.width() * (s / total).clamp(0.0, 1.0) as f32;
    for [a, b] in bands {
        let (a, b) = (x(*a), x(*b));
        p.rect_filled(Rect::from_x_y_ranges((a - 1.0)..=(b + 1.0), r.y_range()), 0.0, t.interference.gamma_multiply(0.35));
    }
    let (lo, hi) = ys.iter().filter(|v| v.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    if lo.is_finite() {
        // Use the range before padding: even a constant microscopic torque is significant.
        let range = hi - lo;
        // A flat line sits in the middle.
        let pad = if hi - lo < 1e-9 * hi.abs().max(1.0) { 1.0f64.max(hi.abs() * 0.1) } else { 0.0 };
        let (lo, hi) = (lo - pad, hi + pad);
        let y = |v: f64| plot.bottom() - plot.height() * ((v - lo) / (hi - lo)) as f32;
        if lo < 0.0 && hi > 0.0 {
            p.line_segment([pos2(plot.left(), y(0.0)), pos2(plot.right(), y(0.0))], Stroke::new(1.0, t.border));
        }
        let pts: Vec<egui::Pos2> = xs.iter().zip(ys).filter(|(_, v)| v.is_finite()).map(|(s, v)| pos2(x(*s), y(*v))).collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.5, t.accent)));
        let font = FontId::proportional(solidcraft_theme::Tokens::get().font_micro);
        p.text(r.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, format!("{} {unit}", short(hi, range)), font.clone(), t.text_dim);
        p.text(r.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, format!("{} {unit}", short(lo, range)), font.clone(), t.text_dim);
        if let Some(v) = value_at(xs, ys, now) {
            p.text(r.right_top() + vec2(-4.0, 2.0), Align2::RIGHT_TOP, format!("{} {unit}", short(v, range)), font, t.text);
        }
    }
    // Where steps 0 and `total` fall, for a scenario or an agent to click between.
    crate::scenario::publish_handle("motion:chart_start", pos2(x(0.0), plot.center().y));
    crate::scenario::publish_handle("motion:chart_end", pos2(x(total), plot.center().y));
    let cx = x(now);
    p.line_segment([pos2(cx, r.top()), pos2(cx, r.bottom())], Stroke::new(1.5, t.warning));
    let pos = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.dragged())?;
    Some((f64::from((pos.x - plot.left()) / plot.width().max(1.0)).clamp(0.0, 1.0) * total).round())
}

pub(super) fn transport(ui: &mut egui::Ui, what: Transport, tip: &str) -> egui::Response {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
    let fill = if resp.hovered() { t.hover } else { t.field };
    ui.painter().rect(r, t.radius_sm.saturating_sub(1), fill, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    let c = r.center();
    let ink = if matches!(what, Transport::Play | Transport::Stop) { t.accent } else { t.icon };
    let p = ui.painter();
    let tri = |dir: f32, x: f32| {
        egui::Shape::convex_polygon(vec![pos2(x - 4.0 * dir, c.y - 5.0), pos2(x + 4.0 * dir, c.y), pos2(x - 4.0 * dir, c.y + 5.0)], ink, Stroke::NONE)
    };
    let bar = |x: f32| egui::Shape::rect_filled(egui::Rect::from_center_size(pos2(x, c.y), vec2(2.0, 10.0)), 0.0, ink);
    match what {
        Transport::Play => drop(p.add(tri(1.0, c.x + 1.0))),
        Transport::Stop => drop(p.rect_filled(egui::Rect::from_center_size(c, vec2(9.0, 9.0)), 1.0, ink)),
        Transport::Back => {
            p.add(bar(c.x + 4.0));
            p.add(tri(-1.0, c.x - 1.0));
        }
        Transport::Forward => {
            p.add(bar(c.x - 4.0));
            p.add(tri(1.0, c.x + 1.0));
        }
        Transport::Start => {
            p.add(bar(c.x - 6.0));
            p.add(tri(-1.0, c.x - 0.5));
            p.add(tri(-1.0, c.x + 5.0));
        }
        Transport::End => {
            p.add(tri(1.0, c.x - 5.0));
            p.add(tri(1.0, c.x + 0.5));
            p.add(bar(c.x + 6.0));
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), solidcraft_ui_text::tr_label(tip)));
    resp.backing_on_hover_text(solidcraft_ui_text::tr_label(tip))
}

pub(super) fn key_strip(ui: &mut egui::Ui, keys: &[u32], total: u32, now: u32, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(240.0, 16.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, t.radius_sm.saturating_sub(1), t.field);
    let x = |s: u32| r.left() + 6.0 + (r.width() - 12.0) * s as f32 / total.max(1) as f32;
    // Keys joined by a line (the motion between them): one straight line from the first to the last.
    let (first, last) = (keys.iter().min(), keys.iter().max());
    if let (Some(a), Some(b)) = (first, last)
        && a != b
    {
        p.line_segment([pos2(x(*a), r.center().y), pos2(x(*b), r.center().y)], Stroke::new(1.5, t.accent.gamma_multiply(0.6)));
    }
    // One diamond per pixel column: a study keyed at every step has several keys to a pixel, and
    // drew thousands of diamonds over each other at every frame while it played.
    let mut columns: Vec<i32> = keys.iter().map(|s| x(*s).round() as i32).collect();
    columns.sort_unstable();
    columns.dedup();
    for q in columns.into_iter().map(|c| pos2(c as f32, r.center().y)) {
        p.add(egui::Shape::convex_polygon(
            vec![q + vec2(0.0, -5.0), q + vec2(5.0, 0.0), q + vec2(0.0, 5.0), q + vec2(-5.0, 0.0)],
            t.accent,
            Stroke::new(1.0, t.on_accent),
        ));
    }
    let px = x(now);
    p.line_segment([pos2(px, r.top()), pos2(px, r.bottom())], Stroke::new(1.5, t.warning));
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn motion_plot_hides_roundoff_but_keeps_small_loads() {
        assert_eq!(short(-1.11e-16, 90.0), "0.000");
        assert_eq!(short(-0.0, 0.0), "0.000");
        assert_eq!(short(2.5e-8, 1.0e-7), "2.50e-8");
        assert_eq!(short(1.11e-16, 0.0), "1.11e-16");
        assert_eq!(short(0.002, 2.0), "0.002");
    }
}
