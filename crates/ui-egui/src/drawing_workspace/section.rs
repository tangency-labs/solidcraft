//! The Section View tool (Drawing › Layout › Views › Section View, #19019). Shift-clicking an
//! existing straight line takes both ends at once. Drawing a new line takes three clicks on the
//! sheet. The first, on or beside a view, starts the cutting line and picks that view; the line
//! follows the pointer (Shift keeps it horizontal or vertical) and the second click ends it; the
//! third click, on one side of the line, says where the section goes. The arrows then look away from
//! that side in third angle and towards it in first, so the drawing's own placement puts the
//! section there, lined up with its parent (`drawing.view.section` with `line_mm`, one undo step).
//! With Half chosen in the panel, the second click is where the line turns and the third where it
//! ends, held square to its first part; a half line turns away from its arrows, so the turn gives
//! them. With Revolved or Removed chosen, the section is its cut face alone (#37702): Revolved turns
//! it into the view, seen from the side of the third click, and Removed puts its middle at that
//! click. Esc, like every tool's, puts the tool away; nothing is made until the last click.
//! The line's two points snap (#33230): onto the end, middle or centre of the line under the pointer,
//! the view's centre or a centre mark's; the second also onto the horizontal or vertical path through
//! the first. The two snap points the pointer rested on last are tracked, as in a sketch: the paths
//! through them guide both points too, and where two cross. The sketch's suppress-snap keys turn
//! that off. The third click never snaps: it says a side or a place, not a point of the line.

use cad_geom::paper_snap::{PaperSnap, paper_snap};
use cad_values::Seg2;
use egui::{Color32, Stroke};
use serde_json::json;
use solidcraft_engine::doc::DocError;
use solidcraft_engine::doc::drawing::Drawing;
use solidcraft_engine::doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
use solidcraft_engine::doc::drawing::view::CutOnly;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetObject};
use solidcraft_engine::geom::cell::Projection;
use solidcraft_engine::geom::paper::{Item, ObjectKind};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drag_snap::{ALIGN_PX, POINT_PX};
use crate::drawing_sheet_page::{HOVER_BAND, OnScreen};
use crate::ui_kit;

use super::edge_pick::{self, Want};

/// How far beside a view's boundary the line may start, in paper mm: a cutting line runs past the
/// part it cuts.
const NEAR_MM: f64 = 20.0;
/// The shortest part of a line the tool and the line's grips take, in paper mm (the Detail tool's least
/// region).
pub(crate) const LEAST_MM: f64 = 0.5;
/// The arrows' length on paper, in mm.
const ARROW_MM: f64 = 6.0;

/// The section the panel's choice makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shape {
    #[default]
    Full,
    /// The second click is the line's turn and the third its end.
    Half,
    /// The cut face of a straight line alone.
    CutOnly(CutOnly),
}

impl Shape {
    /// In the panel's order.
    const ALL: [Shape; 4] = [Shape::Full, Shape::Half, Shape::CutOnly(CutOnly::Revolved), Shape::CutOnly(CutOnly::Removed)];
}

/// What the tool has so far, kept while it is in hand.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Draft {
    /// The view picked, and the line's first point on the sheet.
    pub(crate) start: Option<(u64, Vec2)>,
    /// The line's last point on the sheet, once fixed.
    pub(crate) end: Option<Vec2>,
    /// The sheet the clicks are on: another sheet shown starts the tool again.
    pub(crate) sheet: Option<u64>,
    /// The view chosen before the tool started, from its right-click menu: the first click starts
    /// that view's line wherever it is.
    pub(crate) parent: Option<u64>,
    /// The kind chosen in the panel.
    pub(crate) shape: Shape,
    /// The two snap points the pointer rested on last, newer first: the horizontal and vertical
    /// paths through them guide the line's points ([`crate::inference::remember_recent`]).
    pub(crate) tracked: [Option<Vec2>; 2],
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The view nearest `point`, within [`NEAR_MM`] of its boundary (inside counts as 0); the topmost
/// of those as near. Never one that shows its cut faces alone, which isn't cut again: a revolved
/// section lies over the view a second line would cut.
fn view_near(drawing: Option<&Drawing>, objects: &[SheetObject], point: Vec2) -> Option<u64> {
    let gap = |o: &SheetObject| o.boundary_mm.unwrap_or(o.bounds_mm).distance_to(point);
    objects
        .iter()
        .rev()
        .filter(|o| o.kind == ObjectKind::View && drawing.is_none_or(|d| d.cut_only(o.object).is_none()))
        .map(|o| (gap(o), o.object))
        .filter(|(gap, _)| *gap <= NEAR_MM)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, view)| view)
}

/// The line's end for the pointer at `point`: with `axis` (Shift), along the paper axis nearer it.
pub(crate) fn end_at(start: Vec2, point: Vec2, axis: bool) -> Vec2 {
    let d = point - start;
    match (axis, d.x.abs() >= d.y.abs()) {
        (false, _) => point,
        (true, true) => Vec2::new(point.x, start.y),
        (true, false) => Vec2::new(start.x, point.y),
    }
}

/// The points the pointer at `point` may snap to on `view` ([`snapped`]): the ends and middle of
/// the line under it, or the centre of a round one, from the hover the line tools share (one lookup
/// for each place the pointer rests), never of a section that shows its cut face alone; the view's
/// centre; and each centre mark's middle, of `marks`.
fn snap_points(app: &mut SolveApp, at: OnScreen, marks: &[Vec2], sheet: u64, view: Option<u64>, point: Vec2) -> Vec<Vec2> {
    let band = HOVER_BAND / edge_pick::at_scale(at);
    let under = edge_pick::hovered_want(app, at, sheet, point, band, true, Want::ToCut);
    let mut points = match under.map(|(_, line)| line.shape) {
        Some(edge_pick::Shape::Straight([a, b])) => vec![a, b, a.lerp(b, 0.5)],
        Some(edge_pick::Shape::Round(centre)) => vec![centre],
        Some(edge_pick::Shape::Ellipse(_) | edge_pick::Shape::Other) | None => Vec::new(),
    };
    let drawing = app.session.drawing("drawing.inspect").ok();
    points.extend(view.and_then(|view| drawing?.view_centre(view).ok()));
    points.extend(marks);
    points
}

/// The pointer at `point` as the tool takes it: onto the nearest of [`snap_points`] within
/// [`POINT_PX`] on screen, else onto the horizontal or vertical path through each of `from` within
/// [`ALIGN_PX`] ([`paper_snap`]).
fn snapped(app: &mut SolveApp, at: OnScreen, marks: &[Vec2], sheet: u64, view: Option<u64>, point: Vec2, from: &[Vec2]) -> PaperSnap {
    let points = snap_points(app, at, marks, sheet, view, point);
    let scale = edge_pick::at_scale(at);
    paper_snap(point, &points, from, POINT_PX / scale, ALIGN_PX / scale)
}

/// Shows what a snap took: a ring on the point, and a dashed guide from each point whose path it
/// lies on; and a small cross on each tracked point.
fn paint_snap(painter: &egui::Painter, at: OnScreen, snap: PaperSnap, from: &[Vec2], tracked: &[Vec2]) {
    let to = at.screen(snap.at);
    if snap.point.is_some() {
        crate::tools::highlight_point(painter, to);
    }
    let tokens = Tokens::get();
    let (stroke, arm) = (Stroke::new(1.0, tokens.accent), tokens.space_4);
    for point in tracked.iter().map(|&p| at.screen(p)) {
        painter.line_segment([point - egui::vec2(arm, 0.0), point + egui::vec2(arm, 0.0)], stroke);
        painter.line_segment([point - egui::vec2(0.0, arm), point + egui::vec2(0.0, arm)], stroke);
    }
    for start in snap.held.iter().flatten().filter_map(|&i| from.get(i)) {
        painter.extend(ui_kit::dashed_line(&[at.screen(*start), to], painter.clip_rect(), stroke, 5.0, 3.0));
    }
}

/// The arrows' side, walked from `a` to `b`, for the section to go on `point`'s side of the line:
/// away from the arrows in third angle, towards them in first (as the drawing places it).
fn arrows_for(a: Vec2, b: Vec2, point: Vec2, projection: Projection) -> &'static str {
    let (d, p) = (b - a, point - a);
    // The exact sign of the cross product: a point on the line (or not finite) counts as right.
    let left = cad_geom::exact::diff_products_sign(d.x, p.y, d.y, p.x) == Some(1);
    match (projection, left) {
        (Projection::First, true) | (Projection::Third, false) => "left",
        (Projection::First, false) | (Projection::Third, true) => "right",
    }
}

/// A half line's end for the pointer at `point`: held square to its first part `a`-`b` at the turn `b`.
/// That is a three-point rectangle's far corner from `b` (the sketch tool's rule); a pointer on the
/// first part gives the turn itself, a last part of no length.
fn square_end(a: Vec2, b: Vec2, point: Vec2) -> Vec2 {
    solidcraft_engine::kernel::affine::rectangle_three_point([a.x, a.y], [b.x, b.y], [point.x, point.y], false)
        .map_or(b, |corners| Vec2::new(corners[2][0], corners[2][1]))
}

/// A half line's arrows, walked from `a`: on the side it doesn't turn to at `b` (the line's own rule,
/// so that it keeps three quarters). A left turn (an exact positive cross product) puts them right.
fn arrows_from_turn(a: Vec2, b: Vec2, c: Vec2) -> &'static str {
    let (first, second) = (b - a, c - b);
    if cad_geom::exact::diff_products_sign(first.x, second.y, first.y, second.x) == Some(1) { "right" } else { "left" }
}

/// The `drawing.view.section` parameters for a section of `parent` of `shape` through `points` on the
/// sheet, the tool's last click at `click`: a removed section's middle goes there.
pub(crate) fn params(parent: u64, shape: Shape, points: &[Vec2], arrows: &str, click: Vec2) -> serde_json::Value {
    let points: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    let kind = if shape == Shape::Half { "half" } else { "full" };
    let mut params = json!({"parent": ids::encode(parent), "line_mm": {"kind": kind, "points": points, "arrows": arrows}});
    if let Shape::CutOnly(only) = shape {
        params["cut_only"] = json!(only);
        if only == CutOnly::Removed {
            params["place"] = json!({"at": [click.x, click.y]});
        }
    }
    params
}

/// The arrows' side named as the commands name it.
fn side(arrows: &str) -> ArrowSide {
    if arrows == "left" { ArrowSide::Left } else { ArrowSide::Right }
}

/// Draws the line through `points` on the sheet in `colour`, with arrows at its ends on `arrows`' side
/// when given: the tool's preview, and a cutting line's while its grips drag it.
pub(crate) fn preview(painter: &egui::Painter, at: OnScreen, kind: SectionKind, points: &[Vec2], arrows: Option<ArrowSide>, colour: Color32) {
    let stroke = Stroke::new(1.5, colour);
    for pair in points.windows(2) {
        painter.line_segment([at.screen(pair[0]), at.screen(pair[1])], stroke);
    }
    let Some(side) = arrows else { return };
    // The arrows' way as the command reads `line_mm`: the cutting line's own rule, so the preview
    // points where the section will look. A line too short to be one has no arrows yet.
    let Ok(line) = CuttingLine::new(kind, points.to_vec(), side) else { return };
    let towards = line.first_way().1 * ARROW_MM;
    // As the sheet draws them: a half line's last end runs along the arrows' way and has none.
    let last = points.last().filter(|_| line.last_end_arrowed());
    for end in [points.first(), last].into_iter().flatten() {
        let from = at.screen(*end);
        painter.arrow(from, at.screen(*end + towards) - from, stroke);
    }
}

/// The `drawing.view.edit` that gives section view `view` the cutting line `line`, on its parent's plane.
pub(crate) fn line_edit(view: u64, line: &CuttingLine) -> serde_json::Value {
    let points: Vec<[f64; 2]> = line.points().iter().map(|p| [p.x, p.y]).collect();
    json!({"view": ids::encode(view), "set": {"line": {"kind": line.kind(), "points": points, "arrows": line.arrows()}}})
}

/// Sends section view `view`'s new cutting line as one `drawing.view.edit`, one undo step (#32740):
/// Edit View's Flip and Kind, the section's menu's Flip and its line's grips. A line the drawing's
/// rule refuses sends nothing: the status line gives the rule's words.
pub(crate) fn recut(app: &mut SolveApp, view: u64, line: Result<CuttingLine, DocError>) {
    match line {
        Ok(line) => {
            if let Err(error) = app.run("drawing.view.edit", line_edit(view, &line)) {
                super::say_refused(app, "drawing.view.edit", &error);
            }
        }
        Err(why) => app.set_status(crate::friendly_error("drawing.view.edit", &why.to_string()), true),
    }
}

/// Starts the tool again when `sheet` isn't the one its clicks were on: clicks on one sheet never
/// join clicks on another. The sheet page calls it every frame the tool is in hand.
pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    let draft = app.drawing_workspace.section.unwrap_or_default();
    if draft.sheet != Some(sheet) {
        app.drawing_workspace.section = Some(Draft { sheet: Some(sheet), shape: draft.shape, ..Draft::default() });
    }
}

/// The same projected stroke a dimension would read. A dash or a break may split a
/// straight stroke, so take its two extremes, never the bounding box of a curve.
fn straight_ends(path: &[Seg2]) -> Option<[Vec2; 2]> {
    let edge_pick::Shape::Straight([a, b]) = edge_pick::shape_of(path) else { return None };
    let length = a.dist(b);
    (length.is_finite() && length >= LEAST_MM).then_some([a, b])
}

/// Compare only straight strokes long enough for a cut. Cull distant items before
/// classifying their paths, without letting a nearer curve narrow the search.
fn nearest_straight(items: &[Item], point: Vec2, mut band: f64) -> Option<([Vec2; 2], f64)> {
    let mut best = None;
    for item in items {
        let Item::Stroke { path, .. } = item else { continue };
        let Some((_, distance)) = drawing_scene::nearest_stroke(std::slice::from_ref(item), point, band) else { continue };
        let Some(ends) = straight_ends(path) else { continue };
        band = distance;
        best = Some((ends, distance));
    }
    best
}

/// A model stroke (including a displayed hidden edge), sketch or centre annotation, but none of a view
/// that shows its cut faces alone, which isn't cut again ([`view_near`]).
/// Only the model picker can tell a projected edge from hatching and break marks.
/// Look at the current sheet without drawing any missing views on the window thread.
fn existing_line(app: &mut SolveApp, sheet: u64, parent: Option<u64>, point: Vec2, band: f64) -> Option<(u64, [Vec2; 2])> {
    if !point.is_finite() || !band.is_finite() || band <= 0.0 {
        return None;
    }
    let shown = drawing_scene::extract(&mut app.session, sheet).ok()?;
    let accepts = |id| parent.is_none_or(|wanted| id == wanted) && !shown.stale.contains(&id);
    let mut best = None;
    let mut near = band;
    if let Some(hit) = drawing_scene::line_shown_to_cut_at(&mut app.session, sheet, point, band).ok()?
        && accepts(hit.view)
        && let Some(ends) = straight_ends(&hit.path)
    {
        near = hit.distance_mm;
        best = Some((hit.view, ends));
    }
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    for group in &shown.scene.groups {
        let id = group.object;
        if !matches!(group.kind, ObjectKind::Sketch | ObjectKind::CentreLine | ObjectKind::CentreMark) {
            continue;
        }
        let Some((ends, distance)) = nearest_straight(&group.items, point, near) else { continue };
        let owner = match group.kind {
            ObjectKind::Sketch => {
                let Some(sketch) = drawing.sheet_sketch(id).filter(|s| !s.format) else { continue };
                if shown.stale_sketches.contains(&id) {
                    continue;
                }
                // A sketch on the sheet has no view of its own.
                sketch.owner.view().or(parent).or_else(|| view_near(Some(&**drawing), &shown.objects, point))
            }
            // Automatic annotations carry the view's own id.
            ObjectKind::CentreLine => Some(drawing.centre_lines.by_id(id).map_or(id, |line| line.view)),
            ObjectKind::CentreMark => Some(drawing.centre_marks.by_id(id).map_or(id, |mark| mark.view)),
            _ => continue,
        };
        let cuttable = |owner| drawing.cut_only(owner).is_none() && drawing.view(owner).is_some_and(|view| view.sheet == sheet);
        if let Some(owner) = owner.filter(|&owner| accepts(owner) && cuttable(owner)) {
            near = distance;
            best = Some((owner, ends));
        }
    }
    best
}

/// What the tool reads of the sheet as drawn: its objects, and the middle of each centre mark.
#[derive(Clone, Copy)]
pub(crate) struct Drawn<'a> {
    pub objects: &'a [SheetObject],
    pub marks: &'a [Vec2],
}

/// The tool on the sheet, the pointer at `point`: its preview, and what a click does.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, drawn: Drawn, sheet: u64, point: Vec2, clicked: bool) {
    follow_sheet(app, sheet);
    let mut draft = app.drawing_workspace.section.unwrap_or_default();
    let (shift, off) = painter.ctx().input(|i| (i.modifiers.shift, crate::prefs::suppress_sketch_snap_held(app, i.modifiers)));
    // The suppress-snap keys held: the pointer as it is.
    let snap = |app: &mut SolveApp, view: Option<u64>, from: &[Vec2]| {
        if off { PaperSnap { at: point, point: None, held: [None, None] } } else { snapped(app, at, drawn.marks, sheet, view, point, from) }
    };
    // A snap point the pointer rests on is tracked for the next moves.
    let track = |draft: &mut Draft, snap: PaperSnap| {
        if snap.point.is_some() {
            let [newer, older] = &mut draft.tracked;
            crate::inference::remember_recent(newer, older, snap.at);
        }
    };
    let tracked: Vec<Vec2> = draft.tracked.iter().flatten().copied().collect();
    match (draft.start, draft.end) {
        (None, _) => {
            // Shift takes a straight line under the pointer whole. Away from one the click starts
            // the line there, as without Shift: it may be held already to keep the line level.
            let picked = if shift { existing_line(app, sheet, draft.parent, point, HOVER_BAND / edge_pick::at_scale(at)) } else { None };
            if let Some((view, [mut a, mut b])) = picked {
                // On a half section the end nearest the click is the turn.
                // Prefer the original second end on a tie.
                if draft.shape == Shape::Half && cad_geom::dimension::nearest_within([b.into(), a.into()], point.into(), f64::MAX) == Some(1) {
                    std::mem::swap(&mut a, &mut b);
                }
                preview(painter, at, SectionKind::Full, &[a, b], None, Tokens::get().accent);
                if clicked {
                    draft.start = Some((view, a));
                    draft.end = Some(b);
                }
            } else {
                let drawing = app.session.drawing("drawing.inspect").ok().map(|d| &**d);
                let view = draft.parent.or_else(|| view_near(drawing, drawn.objects, point));
                let snap = snap(app, view, &tracked);
                paint_snap(painter, at, snap, &tracked, &tracked);
                track(&mut draft, snap);
                if clicked {
                    match view {
                        Some(view) => draft.start = Some((view, snap.at)),
                        None => app.set_status(tr!("ui.drawing_section.pick_view"), true),
                    }
                }
            }
        }
        (Some((view, a)), None) => {
            // Shift holds the line along the nearer paper axis, as before, in place of the snaps.
            let b = if shift {
                end_at(a, point, true)
            } else {
                // The first point's paths, then the tracked points' (the first point among them once).
                let from: Vec<Vec2> = std::iter::once(a).chain(tracked.iter().copied().filter(|&p| p != a)).collect();
                let snap = snap(app, Some(view), &from);
                paint_snap(painter, at, snap, &from, &tracked);
                track(&mut draft, snap);
                snap.at
            };
            preview(painter, at, SectionKind::Full, &[a, b], None, Tokens::get().accent);
            if clicked && a.dist(b) >= LEAST_MM {
                draft.end = Some(b);
            }
        }
        (Some((parent, a)), Some(b)) => {
            let (kind, points, arrows) = match draft.shape {
                Shape::Half => {
                    let c = square_end(a, b, point);
                    (SectionKind::Half, vec![a, b, c], arrows_from_turn(a, b, c))
                }
                // Turned in its place, it goes on neither side: the click is where it is seen from.
                Shape::CutOnly(CutOnly::Revolved) => (SectionKind::Full, vec![a, b], arrows_for(a, b, point, Projection::Third)),
                Shape::Full | Shape::CutOnly(CutOnly::Removed) => {
                    let projection = app.session.drawing("drawing.inspect").map_or(Projection::Third, |d| d.projection);
                    (SectionKind::Full, vec![a, b], arrows_for(a, b, point, projection))
                }
            };
            // A half line's last part of no length isn't ended, as its first part isn't.
            let long_enough = points.windows(2).all(|pair| pair[0].dist(pair[1]) >= LEAST_MM);
            preview(painter, at, kind, &points, long_enough.then_some(side(arrows)), Tokens::get().accent);
            if clicked && long_enough {
                match app.run("drawing.view.section", params(parent, draft.shape, &points, arrows, point)) {
                    Ok(_) => {
                        app.drawing_workspace.section = None;
                        super::close_panel(app);
                        return;
                    }
                    // A refused line is drawn again, for the same view: sent as it is, it would
                    // only be refused again. The status names the tool, as the command's own does.
                    Err(error) => {
                        super::say_refused(app, "drawing.view.section", &error);
                        draft = Draft { sheet: draft.sheet, parent: draft.parent, shape: draft.shape, ..Draft::default() };
                    }
                }
            }
        }
    }
    app.drawing_workspace.section = Some(draft);
}

/// The right panel: what the next click does. True when it closes.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let mut draft = app.drawing_workspace.section.unwrap_or_default();
    let cancel = super::inset(ui, |ui| {
        let mut kind = Shape::ALL.iter().position(|shape| *shape == draft.shape).unwrap_or_default();
        let labels = Shape::ALL.map(|shape| match shape {
            Shape::Full => tr!("ui.drawing_section.full"),
            Shape::Half => tr!("ui.drawing_section.half"),
            Shape::CutOnly(CutOnly::Revolved) => tr!("ui.drawing_section.revolved"),
            Shape::CutOnly(CutOnly::Removed) => tr!("ui.drawing_section.removed"),
        });
        ui_kit::choice_row(ui, tr!("ui.drawing_section.kind"), "drawing:section:kind", &mut kind, &labels);
        draft.shape = Shape::ALL.get(kind).copied().unwrap_or_default();
        let step = match (draft.start, draft.end, draft.shape) {
            (None, _, _) => "ui.drawing_section.step_start",
            (Some(_), None, Shape::Half) => "ui.drawing_section.step_turn",
            (Some(_), None, _) => "ui.drawing_section.step_end",
            (Some(_), Some(_), Shape::Full) => "ui.drawing_section.step_side",
            (Some(_), Some(_), Shape::Half) => "ui.drawing_section.step_half_end",
            (Some(_), Some(_), Shape::CutOnly(CutOnly::Revolved)) => "ui.drawing_section.step_revolved",
            (Some(_), Some(_), Shape::CutOnly(CutOnly::Removed)) => "ui.drawing_section.step_removed",
        };
        ui_kit::text(ui, tr(step), ui_kit::Text::Note(step));
        ui.separator();
        ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal).clicked()
    });
    app.drawing_workspace.section = if cancel { None } else { Some(draft) };
    cancel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use solidcraft_engine::doc::drawing::view::ViewKind;

    /// The tool on a sheet with no centre mark drawn.
    fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, objects: &[SheetObject], sheet: u64, point: Vec2, clicked: bool) {
        super::on_sheet(app, painter, at, Drawn { objects, marks: &[] }, sheet, point, clicked);
    }

    /// A drawing of a 100 x 50 x 20 box with its front view at 1:2 centred on (150, 150): the
    /// harness, the sheet, the view and its objects.
    fn front_view() -> (Harness, u64, u64, Vec<SheetObject>) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
        let front = ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(6);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sheet = d.sheets[0].id;
        // Drawn here: until the view is drawn beside the window, a point has no line to snap to.
        assert!(drawing_scene::line_at(&mut h.app.session, sheet, Vec2::new(150.0, 145.0), 0.25).unwrap().is_some());
        let objects = solidcraft_engine::drawing_scene::build(&h.app.session, &d, sheet).unwrap().objects;
        (h, sheet, front, objects)
    }

    /// Section View on the ribbon opens its panel and is drawn as a working tool. A click left of
    /// the front view, a click right of it across its middle and a click above the line make one
    /// full section of the front view in one undo step, above it in third angle where the click
    /// was, and the tool is put away.
    #[test]
    fn three_clicks_make_a_section_view_on_the_clicked_side() {
        let (mut h, sheet, front, objects) = front_view();
        h.app.ui.tab = "DRAWING LAYOUT".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.view.section.planned"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Section));
        let spec = solidcraft_engine::find_command("drawing.view.section.planned").unwrap();
        assert!(!crate::toolbar::coming_soon(&h.app, spec), "drawn as a working tool, not faded");
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let undo = h.app.session.undo.len();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(190.0, 150.0), true);
        assert_eq!(h.app.drawing_workspace.section.and_then(|d| d.end), Some(Vec2::new(190.0, 150.0)));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 200.0), true);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sections: Vec<_> = d.views.iter().filter(|v| matches!(v.kind, ViewKind::Section { parent, .. } if parent == front)).collect();
        assert_eq!(sections.len(), 1, "one section of the front view");
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
        let centre = d.view_centre(sections[0].id).unwrap();
        assert!(centre.y > 150.0 && (centre.x - 150.0).abs() < 1e-6, "above the front view, lined up with it: {centre:?}");
        assert!(h.app.drawing_workspace.options.is_none(), "the tool is put away");
    }

    /// Section View on a view's right-click menu opens the tool with that view picked (#19405): the
    /// first click starts that view's line even far from every view, and three clicks make its
    /// section. A view that isn't there opens nothing.
    #[test]
    fn the_menu_opens_the_tool_for_its_view() {
        let (mut h, sheet, front, objects) = front_view();
        assert!(!crate::drawing_workspace::start_section(&mut h.app, front + 999), "no such view");
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        assert_eq!(h.app.drawing_workspace.options, Some(super::super::Tool::Section));
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let undo = h.app.session.undo.len();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(20.0, 150.0), true);
        assert_eq!(h.app.drawing_workspace.section.and_then(|d| d.start), Some((front, Vec2::new(20.0, 150.0))));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(60.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(40.0, 200.0), true);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        assert_eq!(d.views.iter().filter(|v| matches!(v.kind, ViewKind::Section { parent, .. } if parent == front)).count(), 1);
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    }

    /// A cutting line the drawing refuses, here one beside the view that misses the part, is drawn
    /// again: the status says why, and the next click starts a new line for the same view instead of
    /// sending the refused one again. A line across the view then makes the section in one undo step.
    #[test]
    fn a_refused_line_is_drawn_again() {
        let (mut h, sheet, front, objects) = front_view();
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let undo = h.app.session.undo.len();
        // The front view is 50 x 10 mm round (150, 150): a line at 170 runs beside it.
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 170.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(190.0, 170.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 190.0), true);
        assert_eq!(h.app.session.undo.len(), undo, "the line is refused, nothing is made");
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(said.starts_with("Section View: ") && said.contains("cross"), "the status names the tool and says why: {said}");
        assert!(!said.contains("invalid parameters"), "without the engine's prefix: {said}");
        let draft = h.app.drawing_workspace.section.unwrap_or_default();
        assert_eq!(
            (draft.start, draft.end, draft.parent, draft.sheet),
            (None, None, Some(front), Some(sheet)),
            "back to the first click, for the same view"
        );
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(190.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 190.0), true);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        assert_eq!(d.views.iter().filter(|v| matches!(v.kind, ViewKind::Section { parent, .. } if parent == front)).count(), 1);
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
    }

    /// With Half chosen, three clicks make a half section (#13046): from left of the front view to
    /// its middle, then up. The third click is held square to the first part, and the line's turn
    /// gives the arrows (away from the turn, below the line), so the section goes above in third
    /// angle, in one undo step. Choosing Half keeps it when the sheet starts the tool again.
    #[test]
    fn three_clicks_with_half_chosen_make_a_half_section() {
        let (mut h, sheet, front, objects) = front_view();
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        follow_sheet(&mut h.app, sheet);
        h.app.drawing_workspace.section = h.app.drawing_workspace.section.map(|d| Draft { shape: Shape::Half, ..d });
        follow_sheet(&mut h.app, sheet + 1);
        follow_sheet(&mut h.app, sheet);
        assert!(h.app.drawing_workspace.section.is_some_and(|d| d.shape == Shape::Half), "kept when the tool starts again");
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let undo = h.app.session.undo.len();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(156.0, 200.0), true);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let lines: Vec<_> = d
            .views
            .iter()
            .filter_map(|v| match &v.kind {
                ViewKind::Section { parent, line } if *parent == front => Some((v.id, line.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 1, "one section of the front view");
        let (id, line) = &lines[0];
        assert_eq!((line.kind(), line.arrows()), (SectionKind::Half, ArrowSide::Right));
        let &[a, b, c] = line.points() else { panic!("three points: {line:?}") };
        assert!((b - a).dot(c - b).abs() < 1e-9, "square at the corner: {line:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
        assert!(d.view_centre(*id).unwrap().y > 150.0, "above the front view");
    }

    /// With Revolved or Removed chosen, three clicks make a section of the cut face alone (#37702), in
    /// one undo step each: revolved ones stay on the front view, seen from the clicked side whatever
    /// the drawing's projection; a removed one has its middle where the third click was.
    #[test]
    fn three_clicks_make_a_section_of_the_cut_face_alone() {
        for (projection, only) in [("third", CutOnly::Revolved), ("first", CutOnly::Revolved), ("third", CutOnly::Removed)] {
            let (mut h, sheet, front, objects) = front_view();
            h.app.run("drawing.set", json!({"projection": projection})).unwrap();
            assert!(crate::drawing_workspace::start_section(&mut h.app, front));
            follow_sheet(&mut h.app, sheet);
            h.app.drawing_workspace.section = h.app.drawing_workspace.section.map(|d| Draft { shape: Shape::CutOnly(only), ..d });
            let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
            let at = OnScreen::for_test();
            let undo = h.app.session.undo.len();
            on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 130.0), true);
            on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 170.0), true);
            on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(230.0, 160.0), true);
            let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
            let sections: Vec<_> = d
                .views
                .iter()
                .filter_map(|v| match &v.kind {
                    ViewKind::Section { parent, line } if *parent == front => Some((v.id, line.arrows())),
                    _ => None,
                })
                .collect();
            let status = &h.app.status;
            assert_eq!(sections.len(), 1, "one section of the front view: {status:?}");
            assert_eq!(h.app.session.undo.len(), undo + 1, "in one undo step");
            assert_eq!(d.cut_only(sections[0].0), Some(only));
            // Walked upwards and clicked on the right: the arrows point left, away from the click.
            assert_eq!(sections[0].1, ArrowSide::Left, "{projection} angle, {only:?}");
            let centre = d.view_centre(sections[0].0).unwrap();
            let expected = if only == CutOnly::Revolved { Vec2::new(150.0, 150.0) } else { Vec2::new(230.0, 160.0) };
            assert!(centre.dist(expected) < 1e-9, "{only:?}: {centre:?}");
            // A second line begun just below the front view cuts that view, not the section over it.
            let objects = solidcraft_engine::drawing_scene::build(&h.app.session, &d, sheet).unwrap().objects;
            assert_eq!(objects.iter().filter(|o| o.kind == ObjectKind::View).count(), 2);
            assert_eq!(view_near(Some(&d), &objects, Vec2::new(150.0, 144.0)), Some(front), "{only:?}");
            // Shift takes the front view's 50 mm top edge there too, though a revolved section's own
            // 25 mm edge lies on it, and takes no line of a removed one.
            let (on_top, middle) = (Vec2::new(152.0, 155.0), d.view_centre(sections[0].0).unwrap());
            drawing_scene::line_at(&mut h.app.session, sheet, on_top, 0.25).unwrap();
            let (owner, [a, b]) = existing_line(&mut h.app, sheet, None, on_top, 0.25).unwrap();
            assert!(owner == front && (a.dist(b) - 50.0).abs() < 1e-6, "{only:?}: {a:?} {b:?}");
            let edge = middle + Vec2::new(2.0, 5.0);
            assert!(drawing_scene::line_shown_at(&mut h.app.session, sheet, edge, 0.25).unwrap().is_some(), "{only:?}");
            let taken = existing_line(&mut h.app, sheet, None, edge, 0.25).map(|(owner, _)| owner);
            assert_eq!(taken, (only == CutOnly::Revolved).then_some(front), "{only:?}");
        }
    }

    /// The line starts only on or near a view; a second click on the first point ends nothing; and
    /// a line begun on one sheet starts again on another.
    #[test]
    fn the_line_starts_near_a_view_and_never_has_no_length() {
        let (mut h, sheet, _, objects) = front_view();
        h.step(&json!({"click":{"handle":"button:drawing.view.section.planned"}})).unwrap();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(20.0, 20.0), true);
        assert_eq!(h.app.drawing_workspace.section.and_then(|d| d.start), None, "far from every view");
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.2, 150.0), true);
        assert_eq!(h.app.drawing_workspace.section.and_then(|d| d.end), None, "a line of no length isn't ended");
        follow_sheet(&mut h.app, sheet + 1);
        assert_eq!(h.app.drawing_workspace.section.map(|d| (d.start, d.sheet)), Some((None, Some(sheet + 1))));
    }

    /// The line's points snap (#33230). The front view is 50 x 10 mm round (150, 150): a first click
    /// near its top-left corner starts on the corner, and a second a little off the horizontal
    /// through it ends on that horizontal, so the line runs exactly level. A first click near the
    /// view's centre starts on the centre. The snap's work for one pointer move is the line under
    /// it (its two ends and middle) and the view's centre; the suppress-snap keys leave the pointer
    /// where it is.
    #[test]
    fn the_lines_points_snap_to_a_corner_the_views_centre_and_the_horizontal() {
        let (mut h, sheet, front, objects) = front_view();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let starts_at =
            |h: &Harness, q: Vec2| h.app.drawing_workspace.section.and_then(|d| d.start).is_some_and(|(v, p)| v == front && p.dist(q) < 1e-9);
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(124.0, 146.0), true);
        assert!(starts_at(&h, Vec2::new(125.0, 145.0)), "on the corner: {:?}", h.app.drawing_workspace.section);
        let start = h.app.drawing_workspace.section.and_then(|d| d.start).map(|(_, p)| p).unwrap();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(195.0, 146.5), true);
        assert_eq!(h.app.drawing_workspace.section.and_then(|d| d.end), Some(Vec2::new(195.0, start.y)), "level with the start");

        h.app.drawing_workspace.section = None;
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(151.0, 151.0), true);
        assert!(starts_at(&h, Vec2::new(150.0, 150.0)), "on the view's centre: {:?}", h.app.drawing_workspace.section);

        assert_eq!(snap_points(&mut h.app, at, &[], sheet, Some(front), Vec2::new(124.0, 146.0)).len(), 4);

        // Alt held (one of the suppress-snap keys by default, on every platform): the click starts
        // where it is.
        h.app.drawing_workspace.section = None;
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { events: vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)], ..Default::default() });
        let held = egui::Painter::new(ctx, egui::LayerId::background(), egui::Rect::EVERYTHING);
        on_sheet(&mut h.app, &held, at, &objects, sheet, Vec2::new(124.0, 146.0), true);
        assert!(starts_at(&h, Vec2::new(124.0, 146.0)), "snaps off: {:?}", h.app.drawing_workspace.section);
    }

    /// The line's points snap onto a centre mark's middle (#33230), also when one arm is longer than the
    /// others, when the drawing's marks have a gap round a small cross, with one or without, and when the
    /// mark is turned to lie along a slanted edge, and onto an automatic mark's. At 2:1 the hole's middle
    /// is (90, 150) on paper, away from the view's own centre and its lines: without the mark nothing
    /// there snaps.
    #[test]
    fn the_lines_points_snap_to_the_middle_of_a_centre_mark_with_uneven_arms_and_of_an_automatic_one() {
        for mark in ["automatic", "automatic with a gap", "uneven arms", "a gap", "a gap, no small cross", "turned"] {
            let automatic = mark.starts_with("automatic");
            let (mut h, sheet, front, _) = front_view();
            let hole = json!({"radius": 8, "height": 60, "base": [20, -5, 10], "axis": "Y", "operation": "cut", "targets": ["Block"]});
            h.app.run("solid.cylinder", hole).unwrap();
            let view = ids::encode(front);
            h.app.run("drawing.view.edit", json!({"view": view, "set": {"scale": "2:1"}})).unwrap();
            if mark.contains("a gap") {
                let small = if mark.ends_with("no small cross") { 0.0 } else { 1.0 };
                h.app.run("drawing.center_style.set", json!({"gap_mm": 1.0, "mark_mm": small})).unwrap();
            }
            if automatic {
                h.app.run("drawing.auto_center_mark.set", json!({"view": view, "enabled": true})).unwrap();
            } else {
                let added = h.app.run("drawing.center_mark.add", json!({"view": view, "edge": [28, 0, 10], "overshoot_mm": 2.0})).unwrap();
                h.app.run("drawing.center_mark.edit", json!({"mark": added["mark"], "overshoot_mm": 12.0, "end": "+x"})).unwrap();
                if mark == "turned" {
                    // Along the slanted edge of a chamfer on the block's top right corner, clear of the hole.
                    h.app.run("solid.chamfer", json!({"body": "Block", "edges": [[100, 25, 20]], "distance": 6})).unwrap();
                    h.app.run("drawing.center_mark.align", json!({"marks": [added["mark"]], "edge": [97, 0, 17]})).unwrap();
                }
            }
            let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
            let scene = solidcraft_engine::drawing_scene::build(&h.app.session, &d, sheet).unwrap();
            let middle = Vec2::new(90.0, 150.0);
            assert!(scene.mark_middles.len() == 1 && scene.mark_middles[0].dist(middle) < 1e-6, "{mark}: {:?}", scene.mark_middles);

            let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
            assert!(crate::drawing_workspace::start_section(&mut h.app, front));
            let (at, pointer) = (OnScreen::for_test(), Vec2::new(90.6, 150.6));
            let without = snapped(&mut h.app, at, &[], sheet, Some(front), pointer, &[]);
            assert!(without.point.is_none(), "{mark}: only the mark is there to snap to");
            let drawn = Drawn { objects: &scene.objects, marks: &scene.mark_middles };
            super::on_sheet(&mut h.app, &painter, at, drawn, sheet, pointer, true);
            let start = h.app.drawing_workspace.section.and_then(|draft| draft.start).map(|(_, p)| p);
            assert!(start.is_some_and(|p| p.dist(middle) < 1e-6), "{mark}: {start:?}");
        }
    }

    /// The snaps (#33230) hold for both points of a line whose cut face alone is shown (#37702), and never
    /// take the third click, which says a side or a place. The front view is 50 x 10 mm round (150, 150).
    /// The line starts at the middle of its lower edge and ends on the vertical through it. Clicked 2 mm
    /// left of the line, a revolved section is seen from the left; clicked near the view's top-right corner,
    /// a removed one has its middle at the click and not on the corner. A next line's points then snap to
    /// the front view's top edge, not to the edge the revolved section draws over it.
    #[test]
    fn a_cut_face_lines_points_snap_and_the_click_after_them_does_not() {
        for (only, third) in [(CutOnly::Revolved, Vec2::new(148.0, 165.0)), (CutOnly::Removed, Vec2::new(173.0, 157.0))] {
            let (mut h, sheet, front, objects) = front_view();
            assert!(crate::drawing_workspace::start_section(&mut h.app, front));
            follow_sheet(&mut h.app, sheet);
            h.app.drawing_workspace.section = h.app.drawing_workspace.section.map(|d| Draft { shape: Shape::CutOnly(only), ..d });
            let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
            let at = OnScreen::for_test();
            on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(151.5, 143.0), true);
            on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(152.0, 175.0), true);
            let line = h.app.drawing_workspace.section.and_then(|d| d.start.map(|(_, a)| a).zip(d.end));
            let snapped = [Vec2::new(150.0, 145.0), Vec2::new(150.0, 175.0)];
            assert!(line.is_some_and(|(a, b)| a.dist(snapped[0]) < 1e-9 && b.dist(snapped[1]) < 1e-9), "{only:?}: {line:?}");
            on_sheet(&mut h.app, &painter, at, &objects, sheet, third, true);
            let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
            let made = d.views.iter().find(|v| d.cut_only(v.id) == Some(only));
            let made = made.unwrap_or_else(|| panic!("{only:?}: {:?}", h.app.status));
            let centre = d.view_centre(made.id).unwrap();
            if only == CutOnly::Removed {
                assert!(centre.dist(third) < 1e-9, "at the click: {centre:?}");
                continue;
            }
            let ViewKind::Section { line, .. } = &made.kind else { panic!("a section view") };
            assert_eq!(line.arrows(), ArrowSide::Right, "walked upwards, the arrows point away from the click on the left");
            // The section's own top edge runs from 137.5 to 162.5 over the front view's.
            let edge = Vec2::new(138.0, 155.0);
            drawing_scene::line_at(&mut h.app.session, sheet, edge, 0.25).unwrap();
            let points = snap_points(&mut h.app, at, &[], sheet, Some(front), edge);
            for end in [Vec2::new(125.0, 155.0), Vec2::new(175.0, 155.0)] {
                assert!(points.iter().any(|p| p.dist(end) < 1e-6), "the front view's edge: {points:?}");
            }
            assert!(!points.iter().any(|p| p.dist(Vec2::new(137.5, 155.0)) < 1e-6), "not the section's: {points:?}");
        }
    }

    /// Snap points the pointer rests on are tracked, as a sketch's are (#33230): the two most recent,
    /// and the horizontal and vertical lines through them guide the pointer. Resting on the front
    /// view's top-left corner, then clicking left of the view level with it, starts the line level
    /// with the corner. A line started below the view ends, after a rest on that corner, where the
    /// vertical through the corner crosses the horizontal through the first point. Two are kept: going
    /// back to the older swaps them, a third drops the oldest. The suppress-snap keys track nothing.
    #[test]
    fn tracked_points_guide_the_lines_points() {
        let (mut h, sheet, front, objects) = front_view();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let draft = |h: &Harness| h.app.drawing_workspace.section.unwrap_or_default();
        let (corner, centre, far_corner) = (Vec2::new(125.0, 145.0), Vec2::new(150.0, 150.0), Vec2::new(175.0, 155.0));

        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(124.0, 146.0), false);
        assert_eq!(draft(&h).tracked, [Some(corner), None], "resting on the corner tracks it");
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(100.0, 145.8), true);
        assert_eq!(draft(&h).start.map(|(_, p)| p), Some(Vec2::new(100.0, 145.0)), "level with the corner");

        h.app.drawing_workspace.section = None;
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(100.0, 170.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(124.0, 146.0), false);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(125.7, 169.4), true);
        assert_eq!(draft(&h).end, Some(Vec2::new(125.0, 170.0)), "below the corner, level with the start");

        h.app.drawing_workspace.section = None;
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        for rest in [Vec2::new(124.0, 146.0), Vec2::new(151.0, 151.0), Vec2::new(124.0, 146.0)] {
            on_sheet(&mut h.app, &painter, at, &objects, sheet, rest, false);
        }
        assert_eq!(draft(&h).tracked, [Some(corner), Some(centre)], "going back to the older swaps them");
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(174.0, 154.0), false);
        assert_eq!(draft(&h).tracked, [Some(far_corner), Some(corner)], "a third drops the oldest");

        h.app.drawing_workspace.section = None;
        assert!(crate::drawing_workspace::start_section(&mut h.app, front));
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { events: vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)], ..Default::default() });
        let held = egui::Painter::new(ctx, egui::LayerId::background(), egui::Rect::EVERYTHING);
        on_sheet(&mut h.app, &held, at, &objects, sheet, Vec2::new(124.0, 146.0), false);
        assert_eq!(draft(&h).tracked, [None, None], "snaps off, nothing tracked");
    }

    /// A full section view's menu lines its cutting line up (#33230): Make Horizontal turns a slanted
    /// line level on the sheet about its middle, in one undo step; Make Vertical and Through View
    /// Center are there too, all in its submenu Cutting line. A base view's menu has none of them.
    #[test]
    fn a_section_views_menu_lines_its_cutting_line_up() {
        let (mut h, _, front, _) = front_view();
        let line = json!({"kind": "full", "points": [[-10.0, 0.0], [110.0, 20.0]], "arrows": "right"});
        let made = h.app.run("drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [150.0, 60.0]}})).unwrap();
        let cut = ids::decode(made["view"].as_str().unwrap()).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap().id;
        let rows = |h: &mut Harness, object: u64| {
            h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing, object }];
            crate::context_menu::entries(&h.app, &crate::context_menu::Target::Viewport)
        };
        let lines_up = ["Make Horizontal", "Make Vertical", "Through View Center"];
        let menu = rows(&mut h, cut);
        let row = lines_up.map(|label| menu.iter().find(|row| row.label == label).cloned());
        assert!(row.iter().all(|row| row.as_ref().is_some_and(|row| row.enabled)), "{:?}", menu.iter().map(|row| &row.label).collect::<Vec<_>>());
        let level = row[0].clone().unwrap();
        let steps = h.app.session.undo.len();
        h.app.run(&level.id, level.params.clone().unwrap()).unwrap();
        let points = match &h.app.session.drawing("drawing.inspect").unwrap().view(cut).unwrap().kind {
            ViewKind::Section { line, .. } => line.points().to_vec(),
            _ => Vec::new(),
        };
        assert!(points.len() == 2 && (points[0].y - points[1].y).abs() < 1e-9 && (points[0].y - 10.0).abs() < 1e-9, "{points:?}");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        assert!(rows(&mut h, front).iter().all(|row| !lines_up.contains(&row.label.as_str())), "a base view has none");
    }

    #[test]
    fn existing_section_line_uses_only_the_shown_pocket_edge_of_the_chosen_view() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"})).unwrap();
        // A recess in the back face. Its bottom edge is hidden in the front view.
        let pocket = json!({"length":40,"width":10,"height":10,"corner":[30,40,5],"operation":"cut","targets":["Block"]});
        h.app.run("solid.box", pocket).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let settings = json!({"sheet":"Sheet 1","scale":"1:1","position_mm":[150,150],"visual_style":"visible_hidden"});
        let made = h.app.run("drawing.view.base", settings).unwrap();
        let front = ids::decode(made["view"].as_str().unwrap()).unwrap();
        let sheet = h.app.session.drawing("drawing.inspect").unwrap().sheets[0].id;
        let point = Vec2::new(150.0, 145.0);
        let settle = |h: &mut Harness| drawing_scene::line_at(&mut h.app.session, sheet, point, 0.25).unwrap();
        assert!(settle(&mut h).is_some());
        let (owner, [a, b]) = existing_line(&mut h.app, sheet, None, point, 0.25).unwrap();
        assert_eq!(owner, front);
        assert!((a.dist(b) - 40.0).abs() < 1e-6);
        assert!((a.y - 145.0).abs() < 1e-6 && (b.y - 145.0).abs() < 1e-6);
        assert!(existing_line(&mut h.app, sheet, Some(front + 1), point, 0.25).is_none());
        assert!(existing_line(&mut h.app, sheet, Some(front), point + Vec2::new(0.0, 0.5), 0.25).is_none());
        h.app.run("drawing.view.edit", json!({"view": made["view"], "set":{"visual_style":"visible"}})).unwrap();
        assert!(settle(&mut h).is_none());
        assert!(existing_line(&mut h.app, sheet, None, point, 0.25).is_none());
    }

    #[test]
    fn a_short_sketch_stroke_cannot_hide_a_projected_edge_or_a_line_in_the_same_sketch() {
        let (mut h, sheet, front, _) = front_view();
        h.app.run("drawing.sketch.create", json!({"owner": ids::encode(sheet)})).unwrap();
        h.app.run("sketch.line", json!({"points": [[149.95,145.15],[150.05,145.15]], "infer": false})).unwrap();
        h.app.run("sketch.line", json!({"points": [[120,145.4],[180,145.4]], "infer": false})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        // At half scale the block's lower edge runs 50 mm along y = 145.
        let point = Vec2::new(150.0, 145.15);
        assert!(drawing_scene::line_at(&mut h.app.session, sheet, point, 0.3).unwrap().is_some());
        for (y, expected_y, length) in [(145.15, 145.0, 50.0), (145.24, 145.4, 60.0)] {
            let (owner, [a, b]) = existing_line(&mut h.app, sheet, Some(front), Vec2::new(150.0, y), 0.3).unwrap();
            assert_eq!(owner, front);
            assert!((a.y - expected_y).abs() < 1e-6 && (b.y - expected_y).abs() < 1e-6, "{y}: {a:?} {b:?}");
            assert!((a.dist(b) - length).abs() < 1e-6);
        }
    }

    #[test]
    fn a_section_line_rejects_curves_and_short_strokes() {
        let a = Vec2::ZERO;
        let b = Vec2::new(5.0, 0.0);
        assert_eq!(straight_ends(&[Seg2::Line { a, b }]), Some([a, b]));
        assert_eq!(straight_ends(&[Seg2::Line { a, b: a }]), None);
        assert_eq!(straight_ends(&[Seg2::Line { a, b: Vec2::new(0.1, 0.0) }]), None);
        assert_eq!(straight_ends(&[Seg2::Arc { center: a, radius: 5.0, start: 0.0, sweep: std::f64::consts::PI }]), None);
    }

    /// The arrows look away from the clicked side in third angle and towards it in first, whichever
    /// way the line was drawn; Shift keeps the line along the nearer paper axis.
    #[test]
    fn the_arrows_follow_the_projection_and_the_side() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        let above = Vec2::new(5.0, 3.0);
        assert_eq!(arrows_for(a, b, above, Projection::Third), "right");
        assert_eq!(arrows_for(a, b, above, Projection::First), "left");
        assert_eq!(arrows_for(b, a, above, Projection::Third), "left");
        assert_eq!(end_at(a, Vec2::new(10.0, 2.0), true), Vec2::new(10.0, 0.0));
        assert_eq!(end_at(a, Vec2::new(2.0, 10.0), true), Vec2::new(0.0, 10.0));
        assert_eq!(end_at(a, Vec2::new(2.0, 10.0), false), Vec2::new(2.0, 10.0));
        assert_eq!(
            params(7, Shape::Full, &[a, b], "left", above),
            json!({"parent": ids::encode(7), "line_mm": {"kind": "full", "points": [[0.0, 0.0], [10.0, 0.0]], "arrows": "left"}})
        );
    }
}
