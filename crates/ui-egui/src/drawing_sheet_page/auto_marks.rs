//! Automatic centre marks and centre lines on the sheet (#34859). A click picks one, the pointer
//! lights the one under it, and Delete or the menu's Hide takes the picked one out of its view with
//! `drawing.auto_center_mark.exclude`, one undo step; the view's menu brings them all back with
//! `drawing.auto_center_mark.include`. The pick is kept beside the selection, which names drawing
//! objects (the scene draws an automatic mark as part of its view), as a model note's callout is.

use std::sync::Arc;

use cad_values::Vec2;
use egui::{Color32, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::{drawing::dimension::ModelEdge, ids::encode};
use solidcraft_engine::drawing_scene::{self, AutoMarkState, CutState};
use solidcraft_engine::geom::Seg2Geom;
use solidcraft_engine::geom::paper::Item;

use super::{HOVER_BAND, OnScreen};
use crate::SolveApp;

#[derive(Default)]
pub(crate) struct State {
    /// What the last frame drew, in paint order.
    drawn: Arc<[AutoMarkState]>,
    /// The cutting lines it drew, which are picked before the marks they run over.
    cuts: Arc<[CutState]>,
    /// The one picked, as the last frame drew it.
    picked: Option<AutoMarkState>,
}

/// Which automatic mark of the sheet: the rim it stands on, in its view.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Which {
    view: u64,
    reference: ModelEdge,
    /// Whether it is a centre line, not a centre mark.
    pub line: bool,
}

impl Which {
    pub(crate) fn of(mark: &AutoMarkState) -> Self {
        Self { view: mark.view, reference: mark.reference.clone(), line: mark.line }
    }

    /// What names it in a menu row.
    pub(crate) fn params(&self) -> Value {
        json!({"view": encode(self.view), "reference": self.reference})
    }

    fn is(&self, mark: &AutoMarkState) -> bool {
        self.view == mark.view && self.reference == mark.reference
    }
}

/// `which` as the last frame drew it.
pub(crate) fn find(app: &SolveApp, which: &Which) -> Option<AutoMarkState> {
    app.drawing_workspace.page.auto_marks.drawn.iter().find(|mark| which.is(mark)).cloned()
}

/// Whether `which` is the mark picked on the sheet.
pub(crate) fn is_picked(app: &SolveApp, which: &Which) -> bool {
    picked(app).is_some_and(|mark| which.is(mark))
}

fn same(a: &AutoMarkState, b: &AutoMarkState) -> bool {
    a.view == b.view && a.reference == b.reference
}

/// Keep what the frame drew. A pick follows its mark to where the frame drew it, as when its view
/// moves; one that is no longer drawn goes, and so does one given up for a selection made since.
pub(super) fn keep(app: &mut SolveApp, drawn: Arc<[AutoMarkState]>, cuts: Arc<[CutState]>) {
    let selected = app.session.has_selection();
    let state = &mut app.drawing_workspace.page.auto_marks;
    state.picked = state.picked.take().filter(|_| !selected).and_then(|picked| drawn.iter().find(|mark| same(mark, &picked)).cloned());
    state.drawn = drawn;
    state.cuts = cuts;
}

/// The section view whose cutting line is under paper point `point`, as a click there picks it.
pub(super) fn cut_at(app: &SolveApp, point: Vec2, on: OnScreen) -> Option<u64> {
    drawing_scene::cut_at(&app.drawing_workspace.page.auto_marks.cuts, point, HOVER_BAND / on.scale)
}

/// The automatic mark whose stroke is under paper point `point`, within the page's hover band: none
/// where a section's cutting line is, which a click there picks, as [`drawing_scene::hit_sheet`] does.
pub(super) fn at(app: &SolveApp, point: Vec2, on: OnScreen) -> Option<AutoMarkState> {
    if cut_at(app, point, on).is_some() {
        return None;
    }
    let drawn = &app.drawing_workspace.page.auto_marks.drawn;
    drawing_scene::auto_mark_hit(drawn, point, HOVER_BAND / on.scale).and_then(|index| drawn.get(index)).cloned()
}

/// Every automatic mark under paper point `point`, the one [`at`] finds first.
pub(super) fn all_at(app: &SolveApp, point: Vec2, on: OnScreen) -> Vec<AutoMarkState> {
    let mut left = app.drawing_workspace.page.auto_marks.drawn.to_vec();
    let mut found = Vec::new();
    while let Some(index) = drawing_scene::auto_mark_hit(&left, point, HOVER_BAND / on.scale) {
        found.push(left.remove(index));
    }
    found
}

/// Pick `mark`, in place of the selection, as a click on anything else replaces it.
pub(crate) fn pick(app: &mut SolveApp, mark: AutoMarkState) {
    if app.session.has_selection() {
        crate::viewport::select(app, None, false, false);
    }
    app.drawing_workspace.page.auto_marks.picked = Some(mark);
}

/// The automatic mark picked on the sheet, while the sheet has the selection and nothing is
/// selected: a pick kept for a sheet since left never answers for the model, and something
/// selected since the last frame comes before it.
pub(crate) fn picked(app: &SolveApp) -> Option<&AutoMarkState> {
    let picked = app.drawing_workspace.page.auto_marks.picked.as_ref();
    picked.filter(|_| crate::drawing_workspace::selection_is_drawings(app) && !app.session.has_selection())
}

/// Let go of the picked mark (Escape, or a click on empty paper): whether one was picked.
pub(crate) fn clear(app: &mut SolveApp) -> bool {
    app.drawing_workspace.page.auto_marks.picked.take().is_some()
}

/// Draw `marks` again over the sheet in `colour`, a touch wider than their lines, as a lit object
/// is drawn: what the pointer is over and what is picked.
pub(super) fn paint<'a>(painter: &egui::Painter, on: OnScreen, marks: impl IntoIterator<Item = &'a AutoMarkState>, colour: Color32, width: f32) {
    // Flattened within a quarter of a point, as fine as the eye can tell.
    let tolerance = 0.25 / on.scale.max(f64::MIN_POSITIVE);
    for mark in marks {
        for item in &mark.items {
            let Item::Stroke { path, .. } = item else { continue };
            for seg in path {
                let points: Vec<Pos2> = seg.polyline(tolerance).into_iter().map(|p| on.screen(p)).collect();
                if points.len() > 1 {
                    painter.add(egui::Shape::line(points, Stroke::new(width, colour)));
                }
            }
        }
    }
}

/// Paint the picked mark, and the one under `hover`, in the accent.
pub(super) fn paint_lit(app: &SolveApp, painter: &egui::Painter, on: OnScreen, hover: Option<&AutoMarkState>) {
    let t = solidcraft_theme::Tokens::get();
    let picked = picked(app);
    paint(painter, on, picked.into_iter().chain(hover), t.accent, t.space_2);
}

/// Paint `which` alone, for the row of Select Other the pointer is on.
pub(super) fn paint_listed(app: &SolveApp, painter: &egui::Painter, on: OnScreen, which: &Which) {
    let t = solidcraft_theme::Tokens::get();
    paint(painter, on, find(app, which).as_ref(), t.accent, t.space_2);
}

/// The reference `drawing.auto_center_mark.exclude` and `include` take for `mark`'s rim.
pub(crate) fn reference(mark: &AutoMarkState) -> Value {
    serde_json::to_value(&mark.reference).unwrap_or(Value::Null)
}

/// Hide the automatic mark of view `view` that rim `reference` names, in one undo step.
pub(crate) fn hide(app: &mut SolveApp, view: u64, reference: Value) {
    app.drawing_workspace.page.auto_marks.picked = None;
    if let Err(error) = app.run("drawing.auto_center_mark.exclude", json!({"view": encode(view), "reference": reference})) {
        app.set_status(error, true);
    }
}

/// Delete with an automatic mark picked hides it: whether one was.
pub(crate) fn hide_picked(app: &mut SolveApp) -> bool {
    let Some(mark) = picked(app).cloned() else { return false };
    hide(app, mark.view, reference(&mark));
    true
}

/// Bring back every automatic mark hidden in view `view`, in one undo step.
pub(crate) fn show_hidden(app: &mut SolveApp, view: u64) {
    if let Err(error) = app.run("drawing.auto_center_mark.include", json!({"view": encode(view), "all": true})) {
        app.set_status(error, true);
    }
}
