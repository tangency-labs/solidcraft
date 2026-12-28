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

use egui::Stroke;
use serde_json::json;
use solidcraft_engine::doc::drawing::Drawing;
use solidcraft_engine::doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
use solidcraft_engine::doc::drawing::view::CutOnly;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetObject};
use solidcraft_engine::geom::cell::Projection;
use solidcraft_engine::geom::paper::{Item, ObjectKind};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::Vec2;
use solidcraft_theme::Tokens;
use solidcraft_values::Seg2;

use crate::SolveApp;
use crate::drawing_sheet_page::{HOVER_BAND, OnScreen};
use crate::ui_kit;

/// How far beside a view's boundary the line may start, in paper mm: a cutting line runs past the
/// part it cuts.
const NEAR_MM: f64 = 20.0;
/// The shortest line the tool takes, in paper mm (the Detail tool's least region).
const LEAST_MM: f64 = 0.5;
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
fn end_at(start: Vec2, point: Vec2, axis: bool) -> Vec2 {
    let d = point - start;
    match (axis, d.x.abs() >= d.y.abs()) {
        (false, _) => point,
        (true, true) => Vec2::new(point.x, start.y),
        (true, false) => Vec2::new(start.x, point.y),
    }
}

/// The arrows' side, walked from `a` to `b`, for the section to go on `point`'s side of the line:
/// away from the arrows in third angle, towards them in first (as the drawing places it).
fn arrows_for(a: Vec2, b: Vec2, point: Vec2, projection: Projection) -> &'static str {
    let (d, p) = (b - a, point - a);
    // The exact sign of the cross product: a point on the line (or not finite) counts as right.
    let left = solidcraft_math::exact::diff_products_sign(d.x, p.y, d.y, p.x) == Some(1);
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
    if solidcraft_math::exact::diff_products_sign(first.x, second.y, first.y, second.x) == Some(1) { "right" } else { "left" }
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

/// Draws the line through `points` in the preview colour, with arrows at its ends on `arrows`' side
/// when given.
fn preview(painter: &egui::Painter, at: OnScreen, kind: SectionKind, points: &[Vec2], arrows: Option<&str>) {
    let stroke = Stroke::new(1.5, Tokens::get().accent);
    for pair in points.windows(2) {
        painter.line_segment([at.screen(pair[0]), at.screen(pair[1])], stroke);
    }
    let Some(arrows) = arrows else { return };
    // The arrows' way as the command reads `line_mm`: the cutting line's own rule, so the preview
    // points where the section will look. A line too short to be one has no arrows yet.
    let side = if arrows == "left" { ArrowSide::Left } else { ArrowSide::Right };
    let Ok(line) = CuttingLine::new(kind, points.to_vec(), side) else { return };
    let towards = line.first_way().1 * ARROW_MM;
    for end in [points.first(), points.last()].into_iter().flatten() {
        let from = at.screen(*end);
        painter.arrow(from, at.screen(*end + towards) - from, stroke);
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
    let super::edge_pick::Shape::Straight([a, b]) = super::edge_pick::shape_of(path) else { return None };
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

/// The tool on the sheet, the pointer at `point`: its preview, and what a click does.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, objects: &[SheetObject], sheet: u64, point: Vec2, clicked: bool) {
    follow_sheet(app, sheet);
    let mut draft = app.drawing_workspace.section.unwrap_or_default();
    match (draft.start, draft.end) {
        (None, _) => {
            // Shift takes a straight line under the pointer whole. Away from one the click starts
            // the line there, as without Shift: it may be held already to keep the line level.
            let picked = if painter.ctx().input(|input| input.modifiers.shift) {
                let band = HOVER_BAND / super::edge_pick::at_scale(at);
                existing_line(app, sheet, draft.parent, point, band)
            } else {
                None
            };
            if let Some((view, [mut a, mut b])) = picked {
                // On a half section the end nearest the click is the turn.
                // Prefer the original second end on a tie.
                if draft.shape == Shape::Half && solidcraft_math::dimension::nearest_within([b.into(), a.into()], point.into(), f64::MAX) == Some(1) {
                    std::mem::swap(&mut a, &mut b);
                }
                preview(painter, at, SectionKind::Full, &[a, b], None);
                if clicked {
                    draft.start = Some((view, a));
                    draft.end = Some(b);
                }
            } else if clicked {
                let drawing = app.session.drawing("drawing.inspect").ok().map(|d| &**d);
                match draft.parent.or_else(|| view_near(drawing, objects, point)) {
                    Some(view) => draft.start = Some((view, point)),
                    None => app.set_status(tr!("ui.drawing_section.pick_view"), true),
                }
            }
        }
        (Some((_, a)), None) => {
            let b = end_at(a, point, painter.ctx().input(|i| i.modifiers.shift));
            preview(painter, at, SectionKind::Full, &[a, b], None);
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
            preview(painter, at, kind, &points, long_enough.then_some(arrows));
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
                        app.set_status(crate::friendly_error("drawing.view.section", &error), true);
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

    /// A drawing of a 100 x 50 x 20 box with its front view at 1:2 centred on (150, 150): the
    /// harness, the sheet, the view and its objects.
    fn front_view() -> (Harness, u64, u64, Vec<SheetObject>) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
        let front = ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(6);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sheet = d.sheets[0].id;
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
