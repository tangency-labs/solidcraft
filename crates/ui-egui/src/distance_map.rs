//! Compare Bodies' colours in the window (#40207): the first body coloured by its distance to the
//! second, its key with the range to type, and a label at the largest distance on each side. The
//! distances are measured beside the window: [`tick`] starts a worker
//! ([`solidcraft_engine::Session::start_distance_job`]) while the map on has no measurement yet,
//! an operations row whose X, like Esc, stops it. The numbers shown are those the command replies
//! with; the triangles carry colours alone.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::schema::compare_map::LargestDistance;
use solidcraft_engine::status_items::StatusSetting;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::{msg, tr, tr_by_id};

use crate::SolveApp;
use crate::operations::Outcome;
use crate::ui_kit::{DetailSetting, DetailValue, Details};
use crate::viewport::{AnalysisLegend, Proj};

pub(crate) const COMMAND: &str = "inspect.compare";

/// A map measuring on a worker.
pub struct Measuring {
    pub(crate) job: solidcraft_engine::DistanceJob,
    /// Names the operations-panel row, so a later measuring is not taken for this one.
    pub(crate) serial: u64,
    /// The session it measures for: one in another tab is not this one's.
    session: u64,
}

/// The operations-panel row's key for `m`.
pub(crate) fn key(m: &Measuring) -> String {
    format!("compare_map:{}", m.serial)
}

/// Start the measuring a map wants, take up a finished one, and keep the window drawing while one
/// runs.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(m) = &app.distances_measuring {
        // Another tab, or the map turned off, wants it no more.
        let wanted = m.session == app.session.uid && app.session.distances_asked().is_some();
        if m.job.finished() || !wanted {
            let Some(m) = app.distances_measuring.take() else { return };
            if !wanted {
                m.job.cancel();
            }
            let outcome = if m.job.progress.is_cancelled() { Outcome::Cancelled } else { Outcome::Done };
            crate::operations::ended(app, &key(&m), outcome);
            if let Some(why) = app.session.distances_failed() {
                app.set_status(why, true);
            }
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
    }
    if let Some(job) = app.session.start_distance_job() {
        app.distances_measuring = Some(Measuring { job, serial: crate::operations::serial(), session: app.session.uid });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Stop a running measuring (Esc, or its row's X). `false` when none is running.
pub fn cancel(app: &mut SolveApp) -> bool {
    match &app.distances_measuring {
        Some(m) if !m.job.progress.is_cancelled() => {
            m.job.cancel();
            true
        }
        _ => false,
    }
}

/// Compare Bodies started by hand: the map of the two bodies selected, without the regions, which
/// only a command's reply says.
pub(crate) fn start(app: &mut SolveApp) -> Result<Value, String> {
    app.run(COMMAND, json!({"map": {"only": true}}))
}

/// The distance `mm` with its side, as the view labels it: "+0.31 mm", "−0.02 mm"; zero as it is.
fn signed(app: &SolveApp, mm: f64) -> String {
    let size = crate::prefs::show_mm(app, mm.abs(), 1);
    if size == crate::prefs::show_mm(app, 0.0, 1) {
        size
    } else if mm > 0.0 {
        format!("+{size}")
    } else {
        format!("\u{2212}{size}")
    }
}

/// The key's rows, from the plus end down, then the grey of what is not compared: the shader runs
/// from the curvature ramp's flat end at the range's low end to its tight end at the high one.
pub(crate) fn legend(app: &SolveApp) -> Option<AnalysisLegend> {
    app.session.distances_asked()?;
    let title = solidcraft_ui_text::tr_command(COMMAND, "Compare Bodies");
    let t = Tokens::get();
    let col = solidcraft_theme::srgb;
    let ramp = t.analysis.curvature;
    let mut rows = Vec::new();
    if let Some([low, high]) = app.session.distance_range() {
        rows.push((col(ramp[2]), signed(app, high), false));
        rows.push((col(ramp[1]), signed(app, 0.5 * (low + high)), false));
        rows.push((col(ramp[0]), signed(app, low), false));
    }
    if app.session.distances_kept().is_some_and(|m| !m.measured.not_compared.faces.is_empty()) {
        rows.push((t.body, tr!("ui.compare_map_not_compared").to_owned(), false));
    }
    Some((title, None, rows))
}

/// The range as the status row says it; the measuring while it is fitted to that.
pub(crate) fn setting(app: &SolveApp, range: Option<[f64; 2]>) -> String {
    match range {
        Some([low, high]) => format!("{} … {}", signed(app, low), signed(app, high)),
        None => tr!("ui.compare_map_measuring").to_owned(),
    }
}

/// The details card of the map on: the range and the limit to edit, and what was measured.
pub(crate) fn describe(app: &SolveApp, setting: &StatusSetting, details: &mut Details) {
    let StatusSetting::Distance { body, to, range_mm, fitted, within_mm, .. } = setting else { return };
    let length = |v: f64| DetailValue::Length { value: v, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals };
    let field = |id: &str, label: &str, value: DetailValue| DetailSetting {
        id: id.into(),
        label: tr_by_id(label).to_owned(),
        value,
        enabled: true,
        stacked: false,
    };
    let kept = app.session.distances_kept();
    details.caption = Some(match (&kept, app.session.distances_failed()) {
        (None, Some(why)) => why,
        (None, None) => tr!("ui.compare_map_measuring").to_owned(),
        (Some(_), _) => msg!("ui.compare_map_caption", body = body, to = to).tr().to_string(),
    });
    if let Some([low, high]) = *range_mm {
        details.settings.push(field("high", "ui.compare_map_high", length(high)));
        details.settings.push(field("low", "ui.compare_map_low", length(low)));
    }
    details.settings.push(field("fit", "ui.compare_map_fit", DetailValue::Check(*fitted)));
    details.settings.push(field("limit", "ui.compare_map_limit", DetailValue::Check(within_mm.is_some())));
    if let Some(within) = *within_mm {
        details.settings.push(field("within", "ui.compare_map_within", length(within)));
    }
    let Some(kept) = kept else { return };
    let m = &kept.measured;
    let largest = |d: &Option<LargestDistance>| d.as_ref().map(|d| d.distance_mm);
    let rows = [
        (tr!("ui.compare_map_largest_plus"), largest(&m.largest_positive)),
        (tr!("ui.compare_map_largest_minus"), largest(&m.largest_negative)),
        (tr!("ui.compare_map_mean"), m.mean_mm),
    ];
    details.readout = rows.into_iter().filter_map(|(label, mm)| Some((label.to_owned(), signed(app, mm?)))).collect();
}

/// The command that shows the map of `setting` with field `id` set to `value`, everything else as
/// it is.
pub(crate) fn edit_params(setting: &StatusSetting, id: &str, value: &DetailValue) -> Option<Value> {
    let StatusSetting::Distance { body, to, range_mm, fitted, within_mm, tolerance_mm, spacing_mm } = setting else { return None };
    let number = match value {
        DetailValue::Length { value, .. } => Some(*value),
        _ => None,
    };
    let check = match value {
        DetailValue::Check(on) => Some(*on),
        _ => None,
    };
    let shown = range_mm.filter(|_| !fitted);
    let range = match id {
        "low" => Some([number?, (*range_mm)?[1]]),
        "high" => Some([(*range_mm)?[0], number?]),
        // Off keeps the range as it is fitted now, to edit.
        "fit" => range_mm.filter(|_| check == Some(false)),
        _ => shown,
    };
    let within = match id {
        "within" => Some(number?),
        // On starts at the far end of the colours: nothing they show is lost.
        "limit" => check?.then(|| range_mm.map_or(1.0, |[low, high]| low.abs().max(high.abs()))),
        _ => *within_mm,
    };
    let mut map = json!({"only": true});
    if let Some(range) = range {
        map["range_mm"] = json!(range);
    }
    if let Some(within) = within {
        map["within_mm"] = json!(within);
    }
    Some(json!({"a": body, "b": to, "tolerance": tolerance_mm, "spacing": spacing_mm, "map": map}))
}

/// A ring and a label at the largest distance on each side, over the model.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(asked) = app.session.distances_asked() else { return };
    if !app.body_drawn(&asked.a) {
        return;
    }
    let Some(shown) = app.session.distances_kept() else { return };
    let t = Tokens::get();
    let mark = |d: &LargestDistance| {
        let Some(at) = proj.to_screen(Vec3::from(d.at)) else { return };
        let galley = painter.layout_no_wrap(signed(app, d.distance_mm), egui::FontId::proportional(t.font_body), t.text);
        let pad = egui::vec2(t.space_4, t.space_4);
        let rect = egui::Rect::from_min_size(at + egui::vec2(t.space_12, -t.space_12 - galley.size().y) - pad, galley.size() + 2.0 * pad);
        painter.line_segment([at, rect.left_bottom()], egui::Stroke::new(1.0, t.accent));
        painter.circle_filled(at, 3.0, t.accent);
        painter.circle_stroke(at, 6.0, egui::Stroke::new(1.5, t.accent));
        painter.rect_filled(rect, t.radius_sm, t.panel);
        painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        painter.galley(rect.min + pad, galley, t.text);
    };
    for d in [&shown.measured.largest_positive, &shown.measured.largest_negative].into_iter().flatten() {
        mark(d);
    }
}

/// Draw frames until the map on is measured beside the window.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(1);
    while h.app.distances_measuring.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
}
