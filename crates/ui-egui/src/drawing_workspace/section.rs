//! The Section View tool (Drawing › Layout › Views › Section View, #19019): three clicks on the
//! sheet. The first, on or beside a view, starts the cutting line and picks that view; the line
//! follows the pointer (Shift keeps it horizontal or vertical) and the second click ends it; the
//! third click, on one side of the line, says where the section goes. The arrows then look away from
//! that side in third angle and towards it in first, so the drawing's own placement puts the
//! section there, lined up with its parent (`drawing.view.section` with `line_mm`, one undo step).
//! Esc, like every tool's, puts the tool away; nothing is made until the last click.

use egui::Stroke;
use serde_json::json;
use solidcraft_engine::doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::SheetObject;
use solidcraft_engine::geom::cell::Projection;
use solidcraft_engine::geom::paper::ObjectKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit;

/// How far beside a view's boundary the line may start, in paper mm: a cutting line runs past the
/// part it cuts.
const NEAR_MM: f64 = 20.0;
/// The shortest line the tool takes, in paper mm (the Detail tool's least region).
const LEAST_MM: f64 = 0.5;
/// The arrows' length on paper, in mm.
const ARROW_MM: f64 = 6.0;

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
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The view nearest `point`, within [`NEAR_MM`] of its boundary (inside counts as 0); the topmost
/// of those as near.
fn view_near(objects: &[SheetObject], point: Vec2) -> Option<u64> {
    let gap = |o: &SheetObject| o.boundary_mm.unwrap_or(o.bounds_mm).distance_to(point);
    objects
        .iter()
        .rev()
        .filter(|o| o.kind == ObjectKind::View)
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
    let left = cad_geom::exact::diff_products_sign(d.x, p.y, d.y, p.x) == Some(1);
    match (projection, left) {
        (Projection::First, true) | (Projection::Third, false) => "left",
        (Projection::First, false) | (Projection::Third, true) => "right",
    }
}

/// The `drawing.view.section` parameters for a full section of `parent` along `a`-`b` on the sheet.
pub(crate) fn params(parent: u64, a: Vec2, b: Vec2, arrows: &str) -> serde_json::Value {
    json!({"parent": ids::encode(parent), "line_mm": {"kind": "full", "points": [[a.x, a.y], [b.x, b.y]], "arrows": arrows}})
}

/// Draws the line `a`-`b` in the preview colour, with its arrows on `arrows`' side when given.
fn preview(painter: &egui::Painter, at: OnScreen, a: Vec2, b: Vec2, arrows: Option<&str>) {
    let stroke = Stroke::new(1.5, Tokens::get().accent);
    painter.line_segment([at.screen(a), at.screen(b)], stroke);
    let Some(arrows) = arrows else { return };
    // The arrows' way as the command reads `line_mm`: the cutting line's own rule, so the preview
    // points where the section will look. A line too short to be one has no arrows yet.
    let side = if arrows == "left" { ArrowSide::Left } else { ArrowSide::Right };
    let Ok(line) = CuttingLine::new(SectionKind::Full, vec![a, b], side) else { return };
    let towards = line.first_way().1 * ARROW_MM;
    for end in [a, b] {
        let from = at.screen(end);
        painter.arrow(from, at.screen(end + towards) - from, stroke);
    }
}

/// Starts the tool again when `sheet` isn't the one its clicks were on: clicks on one sheet never
/// join clicks on another. The sheet page calls it every frame the tool is in hand.
pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    if app.drawing_workspace.section.unwrap_or_default().sheet != Some(sheet) {
        app.drawing_workspace.section = Some(Draft { sheet: Some(sheet), ..Draft::default() });
    }
}

/// The tool on the sheet, the pointer at `point`: its preview, and what a click does.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, objects: &[SheetObject], sheet: u64, point: Vec2, clicked: bool) {
    follow_sheet(app, sheet);
    let mut draft = app.drawing_workspace.section.unwrap_or_default();
    match (draft.start, draft.end) {
        (None, _) => {
            if clicked {
                match draft.parent.or_else(|| view_near(objects, point)) {
                    Some(view) => draft.start = Some((view, point)),
                    None => app.set_status(tr!("ui.drawing_section.pick_view"), true),
                }
            }
        }
        (Some((_, a)), None) => {
            let b = end_at(a, point, painter.ctx().input(|i| i.modifiers.shift));
            preview(painter, at, a, b, None);
            if clicked && a.dist(b) >= LEAST_MM {
                draft.end = Some(b);
            }
        }
        (Some((parent, a)), Some(b)) => {
            let projection = app.session.drawing("drawing.inspect").map_or(Projection::Third, |d| d.projection);
            let arrows = arrows_for(a, b, point, projection);
            preview(painter, at, a, b, Some(arrows));
            if clicked {
                match app.run("drawing.view.section", params(parent, a, b, arrows)) {
                    Ok(_) => {
                        app.drawing_workspace.section = None;
                        super::close_panel(app);
                        return;
                    }
                    // A refused line is drawn again, for the same view: sent as it is, it would
                    // only be refused again. The status names the tool, as the command's own does.
                    Err(error) => {
                        app.set_status(crate::friendly_error("drawing.view.section", &error), true);
                        draft = Draft { sheet: draft.sheet, parent: draft.parent, ..Draft::default() };
                    }
                }
            }
        }
    }
    app.drawing_workspace.section = Some(draft);
}

/// The right panel: what the next click does. True when it closes.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let draft = app.drawing_workspace.section.unwrap_or_default();
    let cancel = super::inset(ui, |ui| {
        let step = match (draft.start, draft.end) {
            (None, _) => "ui.drawing_section.step_start",
            (Some(_), None) => "ui.drawing_section.step_end",
            (Some(_), Some(_)) => "ui.drawing_section.step_side",
        };
        ui_kit::text(ui, tr(step), ui_kit::Text::Note(step));
        ui.separator();
        ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal).clicked()
    });
    if cancel {
        app.drawing_workspace.section = None;
    }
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
            params(7, a, b, "left"),
            json!({"parent": ids::encode(7), "line_mm": {"kind": "full", "points": [[0.0, 0.0], [10.0, 0.0]], "arrows": "left"}})
        );
    }
}
