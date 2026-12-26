//! The Drawing workspace's Center Mark tool (#25430): a click on a circle or an arc in a view marks
//! its centre with `drawing.center_mark.add`, one undo step, with the automatic marks' overshoot
//! ([`CENTRE_MARK_OVERSHOOT_MM`]). It picks with the drawing tools' shared pick ([`edge_pick`]) and
//! shades a round edge, an open model arc seen obliquely or a round cut-out of a flat pattern view
//! (#39212), never an outline. The tool stays
//! in hand for the next hole; Esc leaves it.
use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, CENTRE_MARK_OVERSHOOT_MM, SheetObject};
use solidcraft_engine::geom::paper::ObjectKind;
use solidcraft_engine::render::VisualStyle;
use solidcraft_kernel::api::record::Vec2;

use super::close_panel;
use super::edge_pick::{self, Of, Picked, Shape, Want};
use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// The tool's card, as Detail View's (@Nathan-Dane on #25430 and #25431): one line on what a click
/// does, then Finish (D08), which leaves the tool and keeps the marks it made.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let title = tr!("ui.drawing_panel.center_mark");
    if crate::drawing_tool_panel::hint(app, ctx, "drawing:centre_mark", "drawing.centre_mark", title, "ui.drawing_centre_mark_tool.pick").is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`, whose objects the page drew are `objects`: the
/// round edge within `band` millimetres is shaded, and a click marks its centre at once. A click on
/// any other line says what to pick, and a click that picks nothing says why ([`say_why_nothing`]).
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    objects: &[SheetObject],
    sheet: u64,
    point: Vec2,
    band: f64,
    clicked: bool,
) {
    if clicked {
        match edge_pick::pick_want_with_flat(app, sheet, point, band, true, Want::Centre) {
            Ok(Some((view, edge))) if markable(app, view, &edge) => mark(app, view, &edge),
            Ok(Some((view, edge))) => match rim_of_outline(app, view, &edge, point) {
                Some(rim) => mark(app, view, &rim),
                None => app.set_status(tr!("ui.drawing_centre_mark_tool.not_round").to_owned(), true),
            },
            Ok(None) => say_why_nothing(app, objects, point, band),
            Err(error) => app.set_status(error, true),
        }
    }
    if let Some((_, edge)) =
        edge_pick::hovered_want_with_flat(app, at, sheet, point, band, true, Want::Centre).filter(|(view, edge)| markable(app, *view, edge))
    {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
}

/// Says on the status line why a click at paper point `point` picked no line, for the tools that
/// pick holes (Center Mark, Center Line): the view there is shaded with no edges, or has no lines
/// to pick yet (still drawing, failed); else no hole's edge is within `band`
/// millimetres. `objects`: the sheet's objects as the page drew them.
pub(super) fn say_why_nothing(app: &mut SolveApp, objects: &[SheetObject], point: Vec2, band: f64) {
    let views: Vec<SheetObject> = objects.iter().filter(|object| object.kind == ObjectKind::View).copied().collect();
    let bare = drawing_scene::hit(&views, point, band).map(|hit| hit.object).filter(|view| !drawing_scene::has_pickable_lines(&app.session, *view));
    let why = match bare {
        Some(view) if shaded(app, view) => tr!("ui.drawing_hole_pick.shaded"),
        Some(_) => tr!("ui.drawing_hole_pick.no_lines"),
        None => tr!("ui.drawing_hole_pick.no_hole"),
    };
    app.set_status(why.to_owned(), true);
}

/// Whether view `view` is shaded with no edges: its picture draws it.
fn shaded(app: &SolveApp, view: u64) -> bool {
    let resolved = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.resolve_view(view).ok());
    resolved.is_some_and(|resolved| resolved.visual_style.value == VisualStyle::Shaded)
}

/// Both centre tools can use the centre of an open model arc even when its stroke is
/// foreshortened or reduced to a chord. Keep the stroke's actual shape for dimension picks.
pub(super) fn markable(app: &SolveApp, view: u64, edge: &Picked) -> bool {
    if edge.flat_hole().is_some() {
        return true;
    }
    let Of::Edge(index) = edge.of else { return false };
    if matches!(edge.shape, Shape::Round(_)) {
        return edge.has_centre(app, None);
    }
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return false };
    let Ok(resolved) = drawing.resolve_view(view) else { return false };
    // A section's edge numbers belong to the cut body, and a broken view has several translations.
    resolved.cut.is_none()
        && resolved.breaks.is_none()
        && app.session.doc.can_mark_open_arc(&app.session.model, &edge.body, index, &edge.path, &resolved.basis)
}

/// Where the click landed on the outline of a round face (a fillet's torus) with no edge drawn under
/// it: the face's round edge whose circle the outline traces there, picked as that edge (#33115).
fn rim_of_outline(app: &SolveApp, view: u64, outline: &Picked, point: Vec2) -> Option<Picked> {
    let Of::Outline(face) = outline.of else { return None };
    let index = solidcraft_engine::cmd::drawing_traced_edge(&app.session, view, &outline.body, face, &outline.path, &outline.stroke, point, true)?;
    Some(Picked { of: Of::Edge(index), ..outline.clone() })
}

/// Marks the centre of `edge` in view `view`, one undo step. A refusal (a part the view leaves
/// out, an exploded view) goes on the status line in the engine's words.
fn mark(app: &mut SolveApp, view: u64, edge: &Picked) {
    let params = json!({"view": ids::encode(view), "edge": edge.rim(), "overshoot_mm": CENTRE_MARK_OVERSHOOT_MM});
    if let Err(error) = app.run("drawing.center_mark.add", params) {
        app.set_status(error, true);
    }
}
