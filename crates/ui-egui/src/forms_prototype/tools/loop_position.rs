//! Insert Edge's whole loop at a chosen position of the hovered edge instead of the middle of a face.
use super::*;
use solidcraft_engine::doc::expr::Kind;

/// How close to the middle, as a share of the edge, the cursor gives exactly the middle.
const MIDDLE: f64 = 0.02;

#[derive(Default)]
pub(super) struct State {
    /// The Position row: 0 Middle, 1 At cursor.
    pub choice: usize,
    /// `25 %` or a length from the end nearest the cursor; empty follows the cursor.
    pub distance: String,
    /// The last click made while the edge curves were being prepared, with its distance and view. [`tick`] inserts its loop.
    pub click: Option<(curves::Key, String, Proj, Pos2)>,
}
enum Distance {
    Share(f64),
    Length(f64),
}

pub(super) fn at_cursor(app: &SolveApp) -> bool {
    let tools = &app.forms_prototype.tools;
    tools.mode == Mode::Edge && tools.whole_loop && tools.loop_position.choice == 1
}
fn distance(app: &SolveApp) -> Result<Option<Distance>, String> {
    let text = app.forms_prototype.tools.loop_position.distance.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.strip_suffix('%') {
        Some(percent) => controls::number(app, percent, Kind::Unitless).map(|percent| Distance::Share(percent / 100.0)),
        None => controls::number(app, text, Kind::Length).map(Distance::Length),
    }
    .map(Some)
    .ok_or_else(|| tr!(app, "forms.insert.distance_invalid").to_owned())
}
/// The edge under the cursor, where the loop cuts it as a fraction from its lower vertex ID, and
/// whether the cursor is nearer its other end.
pub(super) fn station(app: &SolveApp, proj: &Proj, pos: Pos2) -> Result<Option<([usize; 2], f64, bool)>, String> {
    let Some((edge, cursor, _)) = curves::nearest(app, proj, pos) else { return Ok(None) };
    let from_end = cursor > 0.5;
    let fraction = match distance(app)? {
        None if (cursor - 0.5).abs() <= MIDDLE => 0.5,
        None => (cursor * 100.0).round().clamp(1.0, 99.0) / 100.0,
        Some(Distance::Share(share)) => {
            if from_end {
                1.0 - share
            } else {
                share
            }
        }
        Some(Distance::Length(length)) => {
            let curve = curves::get(app, edge).ok_or_else(|| tr!(app, "forms.prototype.preview_stopped").to_owned())?;
            let found = (length > 0.0).then(|| curve.fraction_at_distance(length, from_end)).transpose();
            found.map_err(|error| error.to_string())?.flatten().unwrap_or(0.0)
        }
    };
    // Faces refined to different depths take a loop only at exact steps of 1/2 to 1/16 of the edge, which a length
    // meets up to rounding.
    let mut steps = (2..=16).map(|parts| (fraction * f64::from(parts)).round() / f64::from(parts));
    let fraction = steps.find(|step| (fraction - step).abs() < 1e-9).unwrap_or(fraction);
    if !(0.01..=0.99).contains(&fraction) {
        return Err(tr!(app, "forms.insert.distance_range").to_owned());
    }
    Ok(Some((edge, fraction, from_end)))
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let [label, middle, cursor, distance_label] =
        ["forms.insert.position", "forms.insert.position_middle", "forms.insert.position_cursor", "forms.insert.distance"]
            .map(|id| app.tr_by_id(id).to_owned());
    let before = app.forms_prototype.tools.loop_position.choice;
    crate::ui_kit::choice_row(ui, &label, "forms_insert_position", &mut app.forms_prototype.tools.loop_position.choice, &[&middle, &cursor]);
    if app.forms_prototype.tools.loop_position.choice != before {
        loop_preview::cancel(app);
    }
    if at_cursor(app) {
        crate::ui_kit::expr_row_as(ui, &distance_label, "forms_insert_distance", &mut app.forms_prototype.tools.loop_position.distance);
        if let Err(error) = distance(app) {
            ui.add(egui::Label::new(egui::RichText::new(solidcraft_display_units::shown(&error)).color(Tokens::get().warning)).wrap());
        }
        if app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_none()) {
            ui.add(egui::Label::new(tr!(app, "forms.insert.unrefined_moves")).wrap());
        }
    }
}
/// Insert the loop of the last click that waited for the edge curves. A click made with another distance or on another
/// Form is dropped.
pub(super) fn tick(app: &mut SolveApp, ui: &egui::Ui) {
    let Some((source, distance, proj, pos)) = app.forms_prototype.tools.loop_position.click.take() else { return };
    if distance != app.forms_prototype.tools.loop_position.distance {
        return;
    }
    if curves::source(app).as_ref() != Some(&source) {
        app.set_status(tr!(app, "forms.prototype.changed_during_fit").to_owned(), true);
        return;
    }
    pointer(app, ui, &proj, pos, true);
}
pub(super) fn pointer(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, pos: Pos2, clicked: bool) {
    if clicked {
        curves::prepare_explicit(app, ui.ctx());
        if !curves::current(app)
            && curves::busy(app)
            && let Some(source) = curves::source(app)
        {
            let state = &mut app.forms_prototype.tools.loop_position;
            state.click = Some((source, state.distance.clone(), *proj, pos));
            return;
        }
    }
    let (edge, fraction, from_end) = match station(app, proj, pos) {
        Ok(Some(station)) => station,
        miss => {
            if miss.is_err() {
                loop_preview::cancel(app);
            }
            if clicked {
                let message = match (miss, loop_preview::unavailable(app)) {
                    (_, Some(reason)) => app.tr_by_id(reason).to_owned(),
                    (Err(message), _) => message,
                    (Ok(_), _) if curves::current(app) => tr!(app, "forms.prototype.insert_curve_miss").to_owned(),
                    (Ok(_), _) => tr!(app, "forms.prototype.previewing").to_owned(),
                };
                app.set_status(message, true);
            }
            return;
        }
    };
    let seed = Seed::Edge(edge, fraction);
    loop_preview::hover(app, ui.ctx(), seed);
    paint_preview(app, ui, proj);
    let tokens = Tokens::get();
    let color = if loop_preview::refused(app) { tokens.warning } else { tokens.accent };
    if let Some(at) = curves::get(app, edge).and_then(|curve| curve.at(fraction).ok()).and_then(|point| proj.to_screen(point)) {
        ui.painter().circle_filled(at, 5.0, color);
    }
    // Measured as the Distance field is.
    let mut label = format!("{}%", (if from_end { 1.0 - fraction } else { fraction } * 1000.0).round() / 10.0);
    if let (Ok(Some(Distance::Length(aim))), Some(ends)) = (distance(app), loop_preview::landing(app)) {
        let length = |mm| crate::prefs::format_length(mm, &app.session.doc.units, app.preferences.length_decimals);
        label = tr!(app, "forms.insert.lands_at", aim = &length(aim), place = &length(ends[usize::from(from_end)]));
    }
    let font = crate::ui_kit::type_face::medium(tokens.font_label);
    ui.painter().text(pos + egui::vec2(tokens.space_8 * 2.0, -tokens.space_8), egui::Align2::LEFT_BOTTOM, label, font, color);
    if clicked {
        loop_preview::commit(app, ui.ctx(), seed);
    }
}
