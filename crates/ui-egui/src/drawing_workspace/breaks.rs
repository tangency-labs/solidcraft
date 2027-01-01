//! Native Break View tool: each pair of sheet picks replaces the saved break list through the
//! engine command. Completed pairs remain while the tool takes another pair. Escape and Finish
//! discard the pending pick. The scene's accepted frame owns all pick and marker geometry.

use cad_values::Vec2;
use egui::Stroke;
use serde_json::json;
use solidcraft_engine::doc::drawing::view::ViewBreaks;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetView, Status};
use solidcraft_engine::geom::drawing_break::Band;
use solidcraft_engine::geom::paper::ObjectKind;
use solidcraft_feature_drawing::view_break::same_shortening_axis;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::{OnScreen, active_sheet};
use crate::ui_kit::{self, Button};

const COMMAND: &str = "drawing.view.break";

#[derive(Clone, Copy, Debug)]
pub(super) struct Draft {
    drawing: Option<u64>,
    sheet: Option<u64>,
    pub(super) view: Option<u64>,
    pub(super) first: Option<f64>,
    pub(super) angle_degrees: f64,
    axis: [f64; 2],
    gap_mm: f64,
    revision: u64,
}

impl Default for Draft {
    fn default() -> Self {
        Self { drawing: None, sheet: None, view: None, first: None, angle_degrees: -90.0, axis: [1.0, 0.0], gap_mm: 5.0, revision: 0 }
    }
}

impl Draft {
    fn saved<'a>(&self, app: &'a SolveApp) -> Option<&'a ViewBreaks> {
        app.session.drawing(COMMAND).ok()?.view(self.view?)?.breaks.as_ref()
    }

    fn bands(&self, app: &SolveApp) -> Vec<Band> {
        self.saved(app).map(|saved| saved.bands.clone()).unwrap_or_default()
    }

    fn angle_rad(&self, app: &SolveApp) -> f64 {
        // Keep the original model-plane normal when an existing angle is only shown in degrees.
        // Even a degrees/radians round trip could change a stored number when adding the next cut.
        self.saved(app)
            .filter(|saved| (self.angle_degrees - saved.line_angle.to_degrees()).abs() <= 1e-10)
            .map_or_else(|| self.angle_degrees.to_radians(), |saved| saved.line_angle)
    }

    fn needs_redraw(&self, app: &SolveApp) -> bool {
        self.saved(app).is_some_and(|saved| self.angle_rad(app) != saved.line_angle || !same_shortening_axis(self.axis, saved.shortening_axis))
    }

    fn choose(&mut self, app: &SolveApp, view: u64) -> bool {
        let Ok(drawing) = app.session.drawing(COMMAND) else { return false };
        let Some(record) = drawing.view(view) else { return false };
        self.drawing = Some(drawing.id);
        self.sheet = Some(record.sheet);
        self.view = Some(view);
        self.first = None;
        self.revision = app.session.revision;
        if let Some(saved) = &record.breaks {
            self.angle_degrees = saved.line_angle.to_degrees();
            self.axis = saved.shortening_axis;
            if let Some(band) = saved.bands.last() {
                self.gap_mm = band.gap_mm;
            }
        }
        true
    }

    fn follow(&mut self, app: &SolveApp, sheet: u64) {
        if self.drawing != app.session.open_drawing || self.sheet != Some(sheet) {
            self.drawing = app.session.open_drawing;
            self.sheet = Some(sheet);
            self.view = None;
            self.first = None;
        }
        if self.revision != app.session.revision {
            self.first = None;
            if let Some(view) = self.view {
                if app.session.drawing(COMMAND).is_ok_and(|drawing| drawing.view(view).is_some_and(|record| record.sheet == sheet)) {
                    self.choose(app, view);
                } else {
                    self.view = None;
                }
            }
            self.revision = app.session.revision;
        }
    }

    fn apply(&mut self, app: &mut SolveApp, bands: Vec<Band>) -> bool {
        let Some(view) = self.view else { return false };
        let params = json!({
            "view": ids::encode(view),
            "angle_rad": self.angle_rad(app),
            "shortening_axis": self.axis,
            "breaks": bands
        });
        match app.run(COMMAND, params) {
            Ok(_) => {
                self.first = None;
                self.revision = app.session.revision;
                true
            }
            Err(error) => {
                super::say_refused(app, COMMAND, &error);
                false
            }
        }
    }
}

pub(super) fn start(app: &mut SolveApp) {
    let mut draft = Draft::default();
    if let Some(sheet) = active_sheet(app) {
        draft.follow(app, sheet);
        if let [solidcraft_engine::Sel::Drawing { drawing, object }] = app.session.selection.as_slice()
            && app.session.open_drawing == Some(*drawing)
            && app.session.drawing(COMMAND).is_ok_and(|record| record.view(*object).is_some_and(|view| view.sheet == sheet))
        {
            draft.choose(app, *object);
        }
    }
    app.drawing_workspace.breaks = Some(draft);
}

fn marker(app: &SolveApp, draft: &Draft, painter: &egui::Painter, at: OnScreen, coordinate: f64) {
    let (Some(drawing), Some(sheet), Some(view)) = (draft.drawing, draft.sheet, draft.view) else { return };
    for line in drawing_scene::break_marker(&app.session, drawing, sheet, view, draft.angle_rad(app), coordinate) {
        painter.line_segment(line.map(|point| at.screen(point)), Stroke::new(1.5, Tokens::get().accent));
    }
}

/// Takes clicks from the ordinary sheet canvas. Only the engine's accepted mapping converts
/// paper positions into the original view plane; a missing frame or an empty gap supplies no pick.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, scene: &SheetView, sheet: u64, point: Option<Vec2>, clicked: bool) {
    let mut draft = app.drawing_workspace.breaks.take().unwrap_or_default();
    draft.follow(app, sheet);
    // Held outlines are display-only: picks and markers belong to a fresh accepted view.
    let views: Vec<_> = scene
        .objects
        .iter()
        .copied()
        .filter(|object| {
            object.kind == ObjectKind::View
                && scene.stale.binary_search(&object.object).is_err()
                && scene
                    .views
                    .binary_search_by_key(&object.object, |view| view.view)
                    .ok()
                    .and_then(|index| scene.views.get(index))
                    .is_some_and(|view| matches!(view.status, Status::Drawn))
        })
        .collect();
    if let Some(first) = draft.first
        && views.iter().any(|view| Some(view.object) == draft.view)
    {
        marker(app, &draft, painter, at, first);
    }
    let candidate = point.and_then(|point| {
        let hit = drawing_scene::hit(&views, point, 0.0)?;
        let mut hovered = draft;
        if hovered.view != Some(hit.object) && !hovered.choose(app, hit.object) {
            return None;
        }
        if hovered.needs_redraw(app) {
            return None;
        }
        let coordinate = drawing_scene::break_pick(&app.session, hovered.drawing?, sheet, hit.object, point, hovered.angle_rad(app))?;
        Some((hovered, coordinate))
    });
    if let Some((hovered, coordinate)) = candidate {
        // Hovering another eligible view previews its first cut without changing selection.
        marker(app, &hovered, painter, at, coordinate);
        if clicked {
            if draft.view != hovered.view {
                draft = hovered;
                if let (Some(drawing), Some(object)) = (draft.drawing, draft.view) {
                    let item = solidcraft_engine::Sel::Drawing { drawing, object };
                    if let Err(error) = app.run("select.set", json!({"items": [item]})) {
                        super::say_refused(app, "select.set", &error);
                    }
                    draft.revision = app.session.revision;
                }
            }
            if let Some(first) = draft.first {
                let mut bands = draft.bands(app);
                bands.push(Band { start: first, end: coordinate, gap_mm: draft.gap_mm });
                draft.apply(app, bands);
            } else {
                draft.first = Some(coordinate);
            }
        }
    } else if clicked {
        let message = if draft.needs_redraw(app) { tr!("ui.drawing_break.redraw_note") } else { tr!("ui.drawing_break.pick_visible") };
        app.set_status(message, true);
    }
    app.drawing_workspace.breaks = Some(draft);
}

/// A placing tool uses the existing inspector and Finish footer. Changing the angle or direction
/// of completed breaks requires an explicit redraw, so old normal offsets are never reinterpreted.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let mut draft = app.drawing_workspace.breaks.take().unwrap_or_default();
    let before = (draft.angle_degrees, draft.axis);
    let count = draft.saved(app).map_or(0, |saved| saved.bands.len());
    let (clear, finish) = super::inset(ui, |ui| {
        // Not as wide as the angle's label, which would leave the sliders no room.
        ui_kit::fitted_form(ui, &[tr!("ui.drawing_break.axis")], |ui| {
            let angle = ui_kit::row(ui, tr!("ui.drawing_break.angle"), |ui| {
                ui_kit::slider_preserving(
                    ui,
                    &mut draft.angle_degrees,
                    -180.0..=180.0,
                    ui_kit::Slider {
                        step: Some(1.0),
                        format: |value| format!("{}°", egui::emath::format_with_decimals_in_range(value, 0..=6)),
                        ..Default::default()
                    },
                )
            });
            crate::scenario::publish_rect("drawing:break:angle", angle.rect);
            let mut axis = if same_shortening_axis(draft.axis, [1.0, 0.0]) {
                0
            } else if same_shortening_axis(draft.axis, [0.0, 1.0]) {
                1
            } else {
                2
            };
            let old_axis = axis;
            let mut labels = vec![tr!("ui.drawing_break.horizontal"), tr!("ui.drawing_break.vertical")];
            if axis == 2 {
                labels.push(tr!("ui.drawing_break.custom"));
            }
            ui_kit::choice_row(ui, tr!("ui.drawing_break.axis"), "drawing:break:axis", &mut axis, &labels);
            if axis != old_axis
                && let Some(chosen) = [[1.0, 0.0], [0.0, 1.0]].get(axis)
            {
                draft.axis = *chosen;
            }
            ui_kit::row(ui, tr!("ui.drawing_break.gap"), |ui| {
                let gap = ui_kit::slider_preserving(
                    ui,
                    &mut draft.gap_mm,
                    0.5..=20.0,
                    ui_kit::Slider {
                        step: Some(0.5),
                        format: |value| format!("{} mm", egui::emath::format_with_decimals_in_range(value, 1..=6)),
                        ..Default::default()
                    },
                );
                crate::scenario::publish_rect("drawing:break:gap", gap.rect);
            });
        });
        let step = if draft.view.is_none() {
            tr!("ui.drawing_break.step_view")
        } else if draft.first.is_none() {
            tr!("ui.drawing_break.step_first")
        } else {
            tr!("ui.drawing_break.step_second")
        };
        ui_kit::text(ui, step, ui_kit::Text::Note("drawing_break_step"));
        ui_kit::text(ui, &tr!("ui.drawing_break.count", count = &count.to_string()), ui_kit::Text::Note("drawing_break_count"));
        let redraw = draft.needs_redraw(app);
        if redraw {
            ui_kit::text(ui, tr!("ui.drawing_break.redraw_note"), ui_kit::Text::Note("drawing_break_redraw"));
        }
        let clear = ui
            .add_enabled_ui(count > 0, |ui| {
                let label = if redraw { tr!("ui.drawing_break.redraw") } else { tr!("ui.drawing_break.clear") };
                let response = ui_kit::button(ui, label, Button::Normal);
                crate::scenario::publish_target("drawing:break:clear", response.rect);
                response.clicked()
            })
            .inner;
        (clear, super::panels::finish_placement(ui))
    });
    if before != (draft.angle_degrees, draft.axis) {
        draft.first = None;
    }
    if clear {
        draft.apply(app, Vec::new());
    }
    app.drawing_workspace.breaks = Some(draft);
    finish
}
