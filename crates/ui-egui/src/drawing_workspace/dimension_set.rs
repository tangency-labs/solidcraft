//! The Drawing workspace's Ordinate and Baseline tools (#33833): a whole set of dimensions from one
//! origin, placed in one go as one dimension. The first click picks the origin, each next one a
//! target, on one view: a hole's centre (a circle or an arc with a centre in the model) or the end of
//! a straight edge nearest the click ([`drawing_picked_corner`]). A point picked again is refused, and
//! so is a target past the engine's [`MAX_SET_TARGETS`].
//!
//! From the first target on, the set follows the pointer as the placed one will be, laid out by
//! `drawing.dimension.add` itself (the Dimension tool's [`laid_out`]): its line passes through the
//! pointer, and it measures across the way the pointer is pulled off its points ([`set_axis`]). A
//! click on the paper away from the view's lines, or Enter, places it; Backspace drops the last pick,
//! and Esc drops them all, through the workspace's own Esc.
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::cmd::drawing_picked_corner;
use solidcraft_engine::doc::drawing::dimension::{MAX_SET_TARGETS, SetKind, check_set_targets};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_dimension_paper::Turn;
use solidcraft_engine::geom::Vec2Geom;
use solidcraft_theme::Tokens;

use super::close_panel;
use super::dimension::{COMMAND, Preview, laid_out};
use super::edge_pick::{Of, Picked, RELAYOUT_PX, Shape, at_scale, hovered, paint_pick, pick};
use crate::{
    SolveApp,
    drawing_sheet_page::OnScreen,
    ui_kit::{self, Button},
};

/// A set's picks and its preview, on one sheet as of one revision of the design.
pub(super) struct Draft {
    sheet: u64,
    revision: u64,
    view: u64,
    kind: SetKind,
    /// How far the view is turned on its sheet: which way the set measures is read on its own axes.
    turn: Turn,
    /// The origin first, then the targets.
    points: Vec<Point>,
    preview: Option<Preview>,
    /// How many previews were laid out: the work-per-move test reads it.
    #[cfg(test)]
    laid_out: usize,
}

/// A picked point: as `drawing.dimension.add` names a corner, and where it is on the sheet.
struct Point {
    corner: Value,
    at: Vec2,
}

fn kind_name(kind: SetKind) -> &'static str {
    match kind {
        SetKind::Ordinate => "ordinate",
        SetKind::Baseline => "baseline",
    }
}

/// Which way a set of `points` measures with the pointer at `at`, all on the view's own axes: pulled
/// up or down off the box round its points, along the view's width; pulled sideways, along its
/// height. Inside the box, along its width.
fn set_axis(points: &[Vec2], at: Vec2) -> &'static str {
    // How far `v` is past the points' span on one axis, 0 within it.
    let outside = |v: f64, along: fn(&Vec2) -> f64| {
        let (lo, hi) = points.iter().map(along).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        (lo - v).max(v - hi).max(0.0)
    };
    if outside(at.x, |p| p.x) > outside(at.y, |p| p.y) { "vertical" } else { "horizontal" }
}

impl Draft {
    /// What `drawing.dimension.add` takes for the set with its line through `at`, or why not yet.
    fn params(&self, at: Vec2) -> Result<Value, String> {
        let [origin, targets @ ..] = self.points.as_slice() else { return Err(String::new()) };
        check_set_targets(self.kind, targets.len()).map_err(|why| crate::i18n::tr_diagnostic(&why.to_string()))?;
        let on_view: Vec<Vec2> = self.points.iter().map(|p| self.turn.back(p.at)).collect();
        let set = json!({
            "origin": origin.corner,
            "targets": targets.iter().map(|p| &p.corner).collect::<Vec<_>>(),
            "direction": set_axis(&on_view, self.turn.back(at)),
        });
        Ok(json!({"view": ids::encode(self.view), "kind": {kind_name(self.kind): set}, "line_through_mm": [at.x, at.y]}))
    }

    /// Takes `point` into the set, or says why not.
    fn add(&mut self, point: Point) -> Result<(), String> {
        if self.points.iter().any(|p| p.corner == point.corner) {
            return Err(tr!("ui.drawing_set_tool.twice").to_owned());
        }
        // The origin and MAX_SET_TARGETS targets are in: one more is past the engine's cap.
        if self.points.len() > MAX_SET_TARGETS {
            let why = check_set_targets(self.kind, self.points.len()).err().map(|why| why.to_string()).unwrap_or_default();
            return Err(crate::i18n::tr_diagnostic(&why));
        }
        self.points.push(point);
        self.preview = None;
        Ok(())
    }
}

/// The point `picked` names for a set, picked at `at` on the sheet: a hole's centre, or the end of a
/// straight edge nearest `at`. None for a line that names neither, such as an outline or a spline.
fn point_of(app: &SolveApp, view: u64, picked: &Picked, at: Vec2) -> Option<Point> {
    match (picked.shape, &picked.of) {
        (Shape::Round(centre), Of::Edge(_)) if picked.has_centre(app) => Some(Point { corner: picked.centre(), at: centre }),
        (Shape::Straight([a, b]), Of::Edge(edge)) => {
            let corner = drawing_picked_corner(&app.session, view, &picked.body, *edge, &picked.path, at)?;
            Some(Point { corner, at: if a.dist(at) <= b.dist(at) { a } else { b } })
        }
        _ => None,
    }
}

pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let draft = app.drawing_workspace.dimension_set.as_ref();
    let refused = draft.and_then(|d| d.preview.as_ref()).and_then(|p| p.refused.clone());
    let key = match (draft.map_or(0, |d| d.points.len()), &refused) {
        (0, _) => "ui.drawing_set_tool.origin",
        (_, Some(_)) => "ui.drawing_dimension_tool.refused",
        _ => "ui.drawing_set_tool.targets",
    };
    let text = match &refused {
        Some(reason) if key == "ui.drawing_dimension_tool.refused" => solidcraft_ui_text::format(key, &[("reason", reason)]),
        _ => solidcraft_ui_text::tr_by_id(key).to_owned(),
    };
    let close = super::inset(ui, |ui| {
        ui_kit::text(ui, &text, ui_kit::Text::Note(key));
        ui.separator();
        ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked()
    });
    if close {
        close_panel(app);
    }
}

/// Whether the tool has picked something for the set it is making.
pub(crate) fn has_picks(app: &SolveApp) -> bool {
    app.drawing_workspace.dimension_set.as_ref().is_some_and(|draft| !draft.points.is_empty())
}

/// Drops the tool's picks, keeping the tool: the first Esc. Whether there were any.
pub(crate) fn clear_picks(app: &mut SolveApp) -> bool {
    app.drawing_workspace.dimension_set.take().is_some_and(|draft| !draft.points.is_empty())
}

/// Backspace: drops the last pick, the origin once no target is left. Whether there was one.
pub(crate) fn drop_last(app: &mut SolveApp) -> bool {
    let Some(draft) = app.drawing_workspace.dimension_set.as_mut() else { return false };
    draft.preview = None;
    draft.points.pop().is_some()
}

/// Adds the set with its line through `at`, as one dimension; on a refusal the status bar says why
/// and the picks stay. Whether it was added.
fn place(app: &mut SolveApp, draft: &Draft, at: Vec2) -> bool {
    match draft.params(at) {
        // `run` puts a refusal's reason in the status bar itself.
        Ok(params) => app.run(COMMAND, params).is_ok(),
        Err(why) => {
            app.set_status(why, true);
            false
        }
    }
}

/// Enter: places the set where its preview is, as a click there would. Whether the tool took the key:
/// only while a preview shows on the drawing's open sheet, as of this revision.
pub(crate) fn place_preview(app: &mut SolveApp) -> bool {
    let revision = app.session.revision;
    let sheet = crate::drawing_sheet_page::active_sheet(app);
    let Some(draft) = app.drawing_workspace.dimension_set.take() else { return false };
    let Some(at) = draft.preview.as_ref().map(|p| p.at).filter(|_| Some(draft.sheet) == sheet && draft.revision == revision) else {
        app.drawing_workspace.dimension_set = Some(draft);
        return false;
    };
    if !place(app, &draft, at) {
        app.drawing_workspace.dimension_set = Some(draft);
    }
    true
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool, kind: SetKind) {
    let revision = app.session.revision;
    let mut draft = app.drawing_workspace.dimension_set.take().filter(|d| d.sheet == sheet && d.revision == revision && d.kind == kind);
    if clicked {
        let hit = match pick(app, sheet, point, band, true) {
            Ok(hit) => hit.filter(|(view, _)| draft.as_ref().is_none_or(|d| d.view == *view)),
            Err(error) => {
                app.set_status(error, true);
                None
            }
        };
        match hit {
            Some((view, picked)) => match point_of(app, view, &picked, point) {
                Some(new) => {
                    let d = draft.get_or_insert_with(|| Draft {
                        sheet,
                        revision,
                        view,
                        kind,
                        turn: picked.turn,
                        points: Vec::new(),
                        preview: None,
                        #[cfg(test)]
                        laid_out: 0,
                    });
                    if let Err(why) = d.add(new) {
                        app.set_status(why, true);
                    }
                }
                None => app.set_status(tr!("ui.drawing_set_tool.no_point"), true),
            },
            // Away from the view's lines: the set goes where the pointer is.
            None => {
                if draft.as_ref().is_some_and(|d| place(app, d, point)) {
                    draft = None;
                }
            }
        }
    }
    // The line a click would pick is shaded first, as the Dimension tool's is.
    if let Some((view, line)) = hovered(app, at, sheet, point, band, true)
        && draft.as_ref().is_none_or(|d| d.view == view)
    {
        paint_pick(painter, at, line.shape, &line.stroke);
    }
    if let Some(d) = &mut draft {
        let stale = d.preview.as_ref().is_none_or(|p| p.at.dist(point) * at_scale(at) > RELAYOUT_PX);
        if stale && d.points.len() > 1 {
            d.preview = d.params(point).ok().map(|params| laid_out(app, &params, point));
            #[cfg(test)]
            {
                d.laid_out += 1;
            }
        }
        let accent = Tokens::get().accent;
        for p in &d.points {
            painter.circle_stroke(at.screen(p.at), 4.0, egui::Stroke::new(2.0, accent));
        }
        if let Some(marks) = d.preview.as_ref().and_then(|p| p.marks.as_ref()) {
            at.paint_preview(painter, marks, Vec2::ZERO, accent);
        }
        painter.ctx().request_repaint();
    }
    app.drawing_workspace.dimension_set = draft;
}

/// How many points the open set tool has picked, and previews it has laid out, for tests.
#[cfg(test)]
pub(crate) fn counts(app: &SolveApp) -> (usize, usize) {
    app.drawing_workspace.dimension_set.as_ref().map_or((0, 0), |d| (d.points.len(), d.laid_out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulled up or down off its points a set measures along the view's width, sideways along its
    /// height, and inside them along its width.
    #[test]
    fn a_set_measures_across_the_way_the_pointer_is_pulled() {
        let points = [Vec2::new(0.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(60.0, 0.0)];
        assert_eq!(set_axis(&points, Vec2::new(20.0, -15.0)), "horizontal");
        assert_eq!(set_axis(&points, Vec2::new(20.0, 40.0)), "horizontal");
        assert_eq!(set_axis(&points, Vec2::new(80.0, 5.0)), "vertical");
        assert_eq!(set_axis(&points, Vec2::new(-30.0, 12.0)), "vertical");
        assert_eq!(set_axis(&points, Vec2::new(30.0, 5.0)), "horizontal");
    }

    /// A set takes its origin and MAX_SET_TARGETS targets. The next pick is refused with the engine's
    /// reason, which the tool puts in the status bar, and the set keeps what it had.
    #[test]
    fn a_target_past_the_cap_is_refused_and_says_why() {
        let point = |i: usize| Point { corner: json!({"probe": i}), at: Vec2::new(i as f64, 0.0) };
        let mut draft =
            Draft { sheet: 1, revision: 0, view: 1, kind: SetKind::Ordinate, turn: Turn::default(), points: Vec::new(), preview: None, laid_out: 0 };
        for i in 0..=MAX_SET_TARGETS {
            assert_eq!(draft.add(point(i)), Ok(()), "pick {i}");
        }
        let why = draft.add(point(MAX_SET_TARGETS + 1)).unwrap_err();
        assert!(why.contains(&MAX_SET_TARGETS.to_string()), "{why}");
        assert_eq!(draft.points.len(), MAX_SET_TARGETS + 1, "the set keeps its origin and {MAX_SET_TARGETS} targets");
    }
}
