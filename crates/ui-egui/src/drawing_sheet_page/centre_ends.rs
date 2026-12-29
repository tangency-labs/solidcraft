//! A selected centre mark's or centre line's ends dragged along their own lines, to set how far each
//! runs past the hole (#32422). The one object selected has a grip on each end, as a selected
//! detail's region has on its outline (`detail_region`). Only the dragged end previews while
//! dragging, in the accent colour. Letting go runs one `drawing.center_mark.edit` or
//! `drawing.center_line.edit` with that `end`, so a drag is one undo step and nothing is measured
//! per frame. With Shift every end takes the dragged end's length. Lengths are paper millimetres
//! past the rim or the joined point, as the record keeps them; where the ends are drawn is the
//! engine's ([`CentreState`]).
use cad_geom::circle_points::{along, moved_along};
use egui::{CursorIcon, PointerButton, Pos2, Rect, Stroke, StrokeKind, vec2};
use serde_json::json;
use solidcraft_engine::{
    doc::{
        drawing::{Drawing, view::ViewKind},
        ids::encode,
    },
    drawing_scene::{CentreEnd, CentreState},
    geom::paper::{MAX_SIDE_MM, ObjectKind},
};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::OnScreen;
use crate::SolveApp;

/// How near the pointer must be to a grip to take it (screen points).
const GRAB_PX: f32 = 8.0;

/// Each end as the sheet drew it, with how far it runs past its rim or point now.
type Ends = Vec<(CentreEnd, f64)>;

#[derive(Clone, Debug)]
pub(super) struct Drag {
    object: u64,
    kind: ObjectKind,
    ends: Ends,
    /// The end taken, by its place in `ends`.
    taken: usize,
    /// Where the press was, on paper.
    pointer: Vec2,
    /// How far the taken end runs past its rim or point now.
    live: f64,
    /// Shift is held: every end takes `live`.
    all: bool,
    revision: u64,
}

/// The centre mark or line selected alone, and its ends. None while its view is drawn out of date
/// (`stale`): the ends are its last drawing, and a length read from them could be stale. None too
/// on a detail view, whose window may cut an end short.
fn target(app: &SolveApp, drawing: &Drawing, centres: &[CentreState], stale: &[u64]) -> Option<(u64, ObjectKind, Ends)> {
    let [solidcraft_engine::Sel::Drawing { drawing: of, object }] = app.session.selection.as_slice() else { return None };
    if *of != drawing.id {
        return None;
    }
    let (view, lengths) = match drawing.centre_mark(*object) {
        Some(mark) => (mark.view, mark.ends().to_vec()),
        None => drawing.centre_line(*object).map(|line| (line.view, line.ends().to_vec()))?,
    };
    if stale.contains(&view) || drawing.view(view).is_some_and(|v| matches!(v.kind, ViewKind::Detail { .. })) {
        return None;
    }
    // The engine lists the ends in the record's order, so each pairs with its own length.
    let state = centres.iter().find(|state| state.object == *object).filter(|state| state.ends.len() == lengths.len())?;
    // A cropped section draws no grip where the crop leaves the end out.
    Some((*object, state.kind, state.ends.iter().copied().zip(lengths).filter(|(end, _)| state.shows(end.end_mm)).collect()))
}

/// The end a press at `screen` takes: the nearest grip in reach.
fn grip_at(ends: &[(CentreEnd, f64)], at: OnScreen, screen: Pos2) -> Option<usize> {
    let on_screen = ends.iter().enumerate().map(|(i, (end, _))| (i, at.screen(end.end_mm)));
    crate::selection::nearest_glyph(on_screen, screen, GRAB_PX).map(|(i, _)| i)
}

/// A drag starting on a grip of the selected centre mark or line.
fn press(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, centres: &[CentreState], stale: &[u64]) -> Option<Drag> {
    let screen = response.ctx.input(|input| input.pointer.press_origin())?;
    if crate::shell::covered(app, screen) {
        return None;
    }
    let (object, kind, ends) = target(app, drawing, centres, stale)?;
    let taken = grip_at(&ends, at, screen)?;
    let live = ends.get(taken)?.1;
    Some(Drag { object, kind, ends, taken, pointer: at.paper(screen), live, all: false, revision: app.session.revision })
}

/// Whether a primary drag now starts on a grip of the selected centre mark or line.
pub(super) fn owns(app: &SolveApp, response: &egui::Response, at: OnScreen, drawing: &Drawing, centres: &[CentreState], stale: &[u64]) -> bool {
    response.dragged_by(PointerButton::Primary) && press(app, response, at, drawing, centres, stale).is_some()
}

/// A drag that starts on a grip of the selected centre mark or line (`None`: it isn't one).
pub(super) fn start(
    app: &SolveApp,
    response: &egui::Response,
    at: OnScreen,
    drawing: &Drawing,
    centres: &[CentreState],
    stale: &[u64],
) -> Option<Drag> {
    press(app, response, at, drawing, centres, stale)
}

/// How far `end`, running `length` past its rim or point, runs once the pointer has gone `by`: along
/// its own line only, never back past the rim or point, and never longer than a sheet.
fn reach(end: &CentreEnd, length: f64, by: Vec2) -> f64 {
    along(end.from_mm, end.end_mm, by).map_or(length, |by| (length + by).clamp(0.0, MAX_SIDE_MM))
}

/// Follow the pointer; on release the length is kept, as one undo step. `None`: the drag is over.
pub(super) fn drag(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, at: OnScreen, mut drag: Drag) -> Option<Drag> {
    let still_selected = matches!(app.session.selection.as_slice(), [solidcraft_engine::Sel::Drawing { object, .. }] if *object == drag.object);
    if drag.revision != app.session.revision || !still_selected {
        return None;
    }
    let Some(pointer) = super::view_tools::drag_point(ui, response) else {
        return ui.input(|input| input.pointer.primary_down()).then_some(drag);
    };
    let (end, length) = drag.ends.get(drag.taken).copied()?;
    drag.live = reach(&end, length, at.paper(pointer) - drag.pointer);
    drag.all = ui.input(|input| input.modifiers.shift);
    if !response.drag_stopped_by(PointerButton::Primary) {
        return Some(drag);
    }
    let changed = if drag.all { drag.ends.iter().any(|(_, length)| *length != drag.live) } else { drag.live != length };
    if changed {
        let mut params = match drag.kind {
            ObjectKind::CentreMark => json!({"mark": encode(drag.object), "overshoot_mm": drag.live}),
            _ => json!({"line": encode(drag.object), "overshoot_mm": drag.live}),
        };
        // Without `end` the edit sets every end.
        if !drag.all {
            params["end"] = json!(end.key);
        }
        let command = if drag.kind == ObjectKind::CentreMark { "drawing.center_mark.edit" } else { "drawing.center_line.edit" };
        if let Err(error) = app.run(command, params) {
            app.set_status(error, true);
        }
    }
    None
}

/// The selected centre mark's or line's grips, and while one is dragged, each end it moves in the
/// accent colour from its rim or point.
pub(super) fn paint(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    at: OnScreen,
    drawing: &Drawing,
    centres: &[CentreState],
    stale: &[u64],
    drag: Option<&Drag>,
    hover: Option<Pos2>,
) {
    let Some((object, _, ends)) = target(app, drawing, centres, stale) else { return };
    let drag = drag.filter(|drag| drag.object == object);
    let tk = Tokens::get();
    let under = drag.map(|drag| drag.taken).or_else(|| hover.and_then(|p| grip_at(&ends, at, p)));
    for (i, (end, length)) in ends.iter().enumerate() {
        let moved = drag.filter(|drag| drag.taken == i || drag.all).and_then(|drag| moved_along(end.from_mm, end.end_mm, drag.live - length));
        if let Some(to) = moved
            && let Some(rim) = moved_along(end.from_mm, end.end_mm, -length)
        {
            painter.line_segment([at.screen(rim), at.screen(to)], Stroke::new(1.5, tk.accent));
        }
        let p = at.screen(moved.unwrap_or(end.end_mm));
        let r = Rect::from_center_size(p, vec2(8.0, 8.0));
        painter.rect_filled(r, 1.0, if under == Some(i) { tk.accent } else { tk.panel });
        painter.rect_stroke(r, 1.0, Stroke::new(1.5, tk.accent), StrokeKind::Middle);
        crate::scenario::publish_handle(&format!("centre_end_{}", end.key), p);
    }
    if under.is_some() {
        ui.ctx().set_cursor_icon(if drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grip follows the pointer only along its own line, from the length it had: a move across
    /// the line changes nothing, and a move back past the rim stops at the rim.
    #[test]
    fn an_end_follows_the_pointer_along_its_line_and_stops_at_the_rim() {
        let end = CentreEnd { key: "+x", end_mm: Vec2::new(15.0, 10.0), from_mm: Vec2::new(5.0, 10.0) };
        assert!((reach(&end, 2.0, Vec2::new(8.0, 0.0)) - 10.0).abs() < 1e-12);
        assert!((reach(&end, 2.0, Vec2::new(0.0, 30.0)) - 2.0).abs() < 1e-12, "across");
        assert_eq!(reach(&end, 2.0, Vec2::new(-20.0, 3.0)), 0.0, "back past the rim");
        assert_eq!(reach(&end, 2.0, Vec2::new(1e9, 0.0)), MAX_SIDE_MM, "no longer than a sheet");
    }
}
