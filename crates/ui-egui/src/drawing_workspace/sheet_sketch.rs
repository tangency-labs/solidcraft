//! What the Sheet Sketch button sketches on (#19046), when nothing selected says it: a click on a view
//! starts a sketch in that view, in the model's sizes, and a click beside the views starts one on
//! the sheet, in the printed sizes. With Ctrl held (Cmd on a Mac) the sheet is taken over a view
//! too. The view a click would take is lit first. The sketch tools take over from there
//! ([`crate::viewport::sheet_sketch`]).
//!
//! In a view's sketch, Project and the drawing tools take the edges the view draws ([`Edge`]).
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::cmd::snap_points_of;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetObject};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{Shape, Sketch};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::edge_pick::{self, Picked};
use super::{Tool, close_panel, detail};
use crate::{SolveApp, ui_kit};

const COMMAND: &str = "drawing.sheet_sketch";

/// Takes the tool in hand on the sheet shown.
pub(crate) fn start(app: &mut SolveApp) {
    close_panel(app);
    app.drawing_workspace.options = Some(Tool::SheetSketch);
}

/// The tool's card: what a click does, then Finish (D08), which leaves the tool.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let step = tr!("ui.drawing_sheet_sketch_tool.pick", key = &ui_kit::chord_label("Ctrl"));
    if crate::drawing_tool_panel::hint(app, ctx, "drawing:sheet_sketch", COMMAND, Tool::SheetSketch.title(), &step).is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`, whose objects the page drew are `objects`: the
/// view a click takes, for the page to light, or none for the sheet itself (`sheet_only`: Ctrl is
/// held). A click starts the sketch there and puts the tool away; refused, the tool stays.
pub(crate) fn on_sheet(app: &mut SolveApp, objects: &[SheetObject], sheet: u64, point: Vec2, sheet_only: bool, clicked: bool) -> Option<u64> {
    let view = if sheet_only { None } else { detail::view_at(objects, point) };
    if clicked {
        match crate::sketch_view::enter_sheet_sketch(app, "drawing.sketch.create", json!({"owner": ids::encode(view.unwrap_or(sheet))})) {
            Ok(()) => {
                close_panel(app);
            }
            Err(error) => app.set_status(error, true),
        }
    }
    view
}

/// The edge of the open sketch's own view that the tool in hand can use: the one under the pointer
/// or, once the pointer has left it, the last one with a centre, so a circle's centre can be reached.
pub(crate) struct Edge {
    view: u64,
    /// The design and the sheet as they were when it was found ([`drawing_scene::drawn_serial`]).
    revision: u64,
    drawn: u64,
    picked: Picked,
    /// The pointer is on it.
    under: bool,
    name: String,
    /// The curves a link to it makes in the sketch, none where it can't be linked.
    lines: Option<Sketch>,
}

impl Edge {
    fn centres(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.lines.iter().flat_map(|lines| (0..lines.curves.len()).filter_map(|i| lines.center(i)))
    }
}

/// The view the open sketch is on; none for a sheet's own sketch.
fn own_view(app: &SolveApp) -> Option<u64> {
    app.session.active_sheet_sketch.as_ref()?.owner.view()
}

/// The line of view `view` under screen point `at`, with the views drawn up to date first for a
/// click (`draw`).
fn line_of(app: &mut SolveApp, view: u64, at: Pos2, draw: bool) -> Option<Picked> {
    let (sheet, page) = crate::drawing_sheet_page::page_shown(app)?;
    let (point, band) = page.pick_at(at);
    let hit =
        if draw { edge_pick::pick(app, sheet, point, band, true).ok().flatten() } else { edge_pick::hovered(app, page, sheet, point, band, true) };
    hit.filter(|(of, _)| *of == view).map(|(_, picked)| picked)
}

/// Finds the edge under the pointer at `at` for Project or a tool that places points, each frame
/// before the tool looks there. The edge is read once, when the pointer comes onto it.
pub(crate) fn follow_edge(app: &mut SolveApp, at: Option<Pos2>) {
    let takes_edges = |tool: &crate::tools::Tool| tool.cmd == "sketch.project" || crate::sketch_tools::places_points(tool);
    let Some(view) = own_view(app).filter(|_| app.tool.as_ref().is_some_and(takes_edges)) else {
        app.drawing_workspace.sketch_edge = None;
        return;
    };
    let under = at.and_then(|at| line_of(app, view, at, false)).filter(|picked| !picked.is_outline());
    let (revision, drawn) = (app.session.revision, drawing_scene::drawn_serial(&app.session));
    let kept = app.drawing_workspace.sketch_edge.take().filter(|edge| (edge.view, edge.revision, edge.drawn) == (view, revision, drawn));
    app.drawing_workspace.sketch_edge = match (under, kept) {
        (Some(picked), Some(kept)) if kept.picked.same(&picked) => Some(Edge { under: true, ..kept }),
        (Some(picked), _) => {
            let name = picked.name();
            let lines = app.session.view_edge_sketch(view, &name).ok();
            Some(Edge { view, revision, drawn, picked, under: true, name, lines })
        }
        (None, kept) => kept.filter(|edge| edge.centres().next().is_some()).map(|edge| Edge { under: false, ..edge }),
    };
}

/// The view's edge a point being drawn can snap to: its name and its curves in the sketch.
pub(crate) fn snap_edge(app: &SolveApp) -> Option<(&str, &Sketch)> {
    let edge = app.drawing_workspace.sketch_edge.as_ref()?;
    Some((&edge.name, edge.lines.as_ref()?))
}

/// The end, centre or middle of the edge ([`snap_edge`]) nearest `point`, within `reach` of it: where
/// it is, what the snap's badge says and the snap's text. Only a middle, within `mid_reach`, for
/// `mid_only`.
pub(crate) fn snap_place(
    (name, lines): (&str, &Sketch),
    point: Vec2,
    reach: f64,
    mid_reach: f64,
    mid_only: bool,
) -> Option<(Vec2, &'static str, String)> {
    let mut places = Vec::new();
    for (i, curve) in lines.curves.iter().enumerate() {
        let ends = curve.kind.ends();
        for p in snap_points_of(&curve.kind).into_iter().filter(|_| !mid_only) {
            let Some(at) = lines.point(p) else { continue };
            let label = if ends.is_some_and(|(a, b)| p == a || p == b) { "End" } else { "Ctr" };
            places.push((at, label, reach, format!("vertex:{name}:{},{}", at.x, at.y)));
        }
        // An edge that makes several curves has no one middle.
        if let (Some(Shape::Line { a, b }), 1) = (lines.shape(i), lines.curves.len()) {
            places.push(((a + b) * 0.5, "Mid", mid_reach, format!("mid:{name}")));
        }
    }
    let near = places.into_iter().filter(|(at, _, reach, _)| at.dist(point) < *reach);
    near.min_by(|a, b| a.0.dist(point).total_cmp(&b.0.dist(point))).map(|(at, label, _, snap)| (at, label, snap))
}

/// What Project takes at a click at screen point `at`: the edge of the sketch's view there, or why
/// there is none.
pub(crate) fn project_ref(app: &mut SolveApp, at: Pos2) -> Result<Value, String> {
    let picked = own_view(app).and_then(|view| line_of(app, view, at, true));
    match picked {
        Some(picked) if picked.is_outline() => Err(tr!("ui.drawing_sheet_sketch_tool.outline").to_string()),
        Some(picked) => Ok(json!(picked.name())),
        None => Err(tr!("sketch.project.nothing_under_cursor").to_string()),
    }
}

/// Lights the edge a click would take, and marks its centre for a tool that places points. `proj` and
/// `plane` are the sketch's.
pub(crate) fn paint_edge(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, plane: &cad_values::Plane) {
    let Some(edge) = app.drawing_workspace.sketch_edge.as_ref() else { return };
    let Some((_, page)) = crate::drawing_sheet_page::page_shown(app) else { return };
    if edge.under {
        edge_pick::paint_pick(painter, page, edge.picked.shape, &edge.picked.stroke);
    }
    if app.tool.as_ref().is_some_and(crate::sketch_tools::places_points) {
        for at in edge.centres().filter_map(|centre| proj.to_screen(plane.to_world(centre))) {
            painter.circle_stroke(at, 3.0, egui::Stroke::new(1.5, Tokens::get().accent));
        }
    }
}
