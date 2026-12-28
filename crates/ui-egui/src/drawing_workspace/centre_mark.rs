//! The Drawing workspace's Center Mark tool (#25430): a click on a circle or an arc in a view marks
//! its centre with `drawing.center_mark.add`, one undo step, running the drawing's centre style's
//! extension past it, as automatic marks do ([`centre_style`]). It picks with the drawing tools'
//! shared pick ([`edge_pick`]) and shades a round edge or an open model arc seen obliquely, never an
//! outline. With the card's option on, a click on a slot's round end marks the whole slot
//! (#38838). The tool stays in hand for the next hole; Esc leaves it. Opened by the sheet menu's
//! Align to Edge (#32487), it picks a straight edge for the selected marks instead.
use serde_json::json;
use solidcraft_engine::doc::drawing::centre_mark::CentreStyle;
use solidcraft_engine::doc::drawing::dimension::EdgePick;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetObject};
use solidcraft_engine::geom::paper::ObjectKind;
use solidcraft_engine::render::VisualStyle;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_ui_text::tr_by_id;

use super::close_panel;
use super::edge_pick::{self, Of, Picked, Shape, Want};
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use crate::{SolveApp, drawing_sheet_page::OnScreen, drawing_tool_panel};

/// The tool's card, as Detail View's (@Nathan-Dane on #25430 and #25431): one line on what a click
/// does and whether a slot is marked whole (#38838), then Finish (D08), which leaves the tool and
/// keeps the marks it made. While it aligns marks, the line asks for a straight edge.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let title = tr!("ui.drawing_panel.center_mark");
    let (key, command) = ("drawing:centre_mark", "drawing.centre_mark");
    let answer = if app.drawing_workspace.centre_align.is_some() {
        drawing_tool_panel::hint(app, ctx, key, command, title, ALIGN_PICK)
    } else {
        drawing_tool_panel::placing(app, ctx, key, command, title, None, |app, body| {
            let step = "ui.drawing_centre_mark_tool.pick";
            let slots = tr_by_id("ui.drawing_centre_mark_tool.slots");
            body.fields(vec![
                Field::hint(step, tr_by_id(step)),
                Field::toggle("centre_mark_slots", slots, &mut app.drawing_workspace.centre_mark_slots),
            ]);
        })
    };
    if answer.is_some() {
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
    if let Some(marks) = app.drawing_workspace.centre_align.clone() {
        return align_on_sheet(app, painter, at, &marks, sheet, point, band, clicked);
    }
    if clicked {
        match edge_pick::pick_want(app, sheet, point, band, true, Want::Centre) {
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
        edge_pick::hovered_want(app, at, sheet, point, band, true, Want::Centre).filter(|(view, edge)| markable(app, *view, edge))
    {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
}

/// The step line while the tool aligns marks.
const ALIGN_PICK: &str = "ui.drawing_centre_mark_tool.align_pick";

/// Align to Edge (#32487): the tool turns centre marks `marks` to lie along the next straight edge
/// clicked, with `drawing.center_mark.align` in one undo step, then is put away. Only straight edges
/// are shaded; a click on anything else says what to pick. A refusal (an edge seen end on, marks on
/// another view) goes on the status line in the engine's words, and the tool stays for another try.
fn align_on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, marks: &[u64], sheet: u64, point: Vec2, band: f64, clicked: bool) {
    if clicked {
        match edge_pick::pick(app, sheet, point, band, true) {
            Ok(Some((_, edge))) if straight(&edge) => {
                let marks: Vec<String> = marks.iter().map(|mark| ids::encode(*mark)).collect();
                match app.run("drawing.center_mark.align", json!({"marks": marks, "edge": edge.edge()})) {
                    Ok(_) => {
                        close_panel(app);
                    }
                    Err(error) => app.set_status(error, true),
                }
                return;
            }
            Ok(_) => app.set_status(tr!("ui.drawing_centre_mark_tool.align_pick").to_owned(), true),
            Err(error) => app.set_status(error, true),
        }
    }
    if let Some((_, edge)) = edge_pick::hovered(app, at, sheet, point, band, true).filter(|(_, edge)| straight(edge)) {
        edge_pick::paint_pick(painter, at, edge.shape, &edge.stroke);
    }
}

/// Whether `edge` is a straight edge a mark can lie along: a line on paper, not an outline.
fn straight(edge: &Picked) -> bool {
    !edge.is_outline() && matches!(edge.shape, Shape::Straight(_))
}

/// Says on the status line why a click at paper point `point` picked no line, for the tools that
/// pick holes (Center Mark, Center Line): the view there is shaded with no edges, or has no lines
/// to pick yet (still drawing, failed, a flat pattern); else no hole's edge is within `band`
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

/// The centre style of the drawing open (`drawing.center_style.set`), which a new mark or line from
/// the Center Mark and Center Line tools starts from; the default with no drawing open.
pub(super) fn centre_style(app: &SolveApp) -> CentreStyle {
    app.session.drawing("drawing.inspect").map_or(CentreStyle::DEFAULT, |drawing| drawing.centre_style())
}

/// Where the click landed on the outline of a round face (a fillet's torus) with no edge drawn under
/// it: the face's round edge whose circle the outline traces there, picked as that edge (#33115).
fn rim_of_outline(app: &SolveApp, view: u64, outline: &Picked, point: Vec2) -> Option<Picked> {
    let Of::Outline(face) = outline.of else { return None };
    let index = solidcraft_engine::cmd::drawing_traced_edge(&app.session, view, &outline.body, face, &outline.path, &outline.stroke, point, true)?;
    Some(Picked { of: Of::Edge(index), ..outline.clone() })
}

/// Whether `edge` is a round end of a slot that a mark can be on.
fn slot_end(app: &SolveApp, edge: &Picked) -> bool {
    let Of::Edge(index) = edge.of else { return false };
    let pick = EdgePick::Index { body: edge.body.clone(), index };
    app.session.doc.slot_reference(&app.session.model, &pick, &edge.path).is_ok()
}

/// Marks the centre of `edge` in view `view`, one undo step. A refusal (a part the view leaves
/// out, an exploded view) goes on the status line in the engine's words. With the card's option on, a
/// slot's round end marks the whole slot (#38838); any other round edge is marked as without it.
fn mark(app: &mut SolveApp, view: u64, edge: &Picked) {
    let mut params = json!({"view": ids::encode(view), "edge": edge.edge(), "overshoot_mm": centre_style(app).extension_mm});
    if app.drawing_workspace.centre_mark_slots && slot_end(app, edge) {
        params["slot"] = json!(true);
    }
    if let Err(error) = app.run("drawing.center_mark.add", params) {
        app.set_status(error, true);
    }
}
