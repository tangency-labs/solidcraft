//! The Detail View tool (Drawing › Layout › Views › Detail View) and a detail view's card (#25423).
//! The tool is three clicks on the sheet. The first, inside a view, is the centre of the region;
//! the region follows the pointer, a circle through it (or a rectangle with a corner on it), and
//! the second click fixes it; the detail, at twice its parent's scale, follows the pointer, and the
//! third click places it there (`drawing.view.detail`). Its card chooses Circle or Rectangle and
//! says what the next click does; Finish, Cancel and Esc put the tool away, and nothing is made
//! until the last click. The new view's card then opens, as editing a detail view opens it: the
//! region's shape, centre and size on the parent's plane, its border and location references, with Cancel, Apply and OK
//! (D08), one undo step for each Apply or OK. View settings… opens Edit View for the view's other
//! settings.

use cad_values::Vec2;
use egui::{Pos2, Stroke};
use serde_json::json;
use solidcraft_engine::doc::drawing::view::{DetailBoundary, ViewKind};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::SheetObject;
use solidcraft_engine::geom::paper::ObjectKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use super::panels::Tool;
use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit::{Action, parse_number};

/// What the tool has so far, kept while it is in hand.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Draft {
    /// The region is a rectangle, not a circle.
    pub(crate) rectangle: bool,
    /// The view picked, and the region's centre on the sheet.
    pub(crate) centre: Option<(u64, Vec2)>,
    /// The region's half size on the sheet, once fixed: its radius, or its half width and height.
    pub(crate) half: Option<Vec2>,
    /// The sheet the clicks are on: another sheet shown starts the tool again.
    pub(crate) sheet: Option<u64>,
}

/// The view whose region holds `point`, the topmost of those that do.
fn view_at(objects: &[SheetObject], point: Vec2) -> Option<u64> {
    objects.iter().rev().filter(|o| o.kind == ObjectKind::View).find(|o| o.boundary_mm.unwrap_or(o.bounds_mm).contains(point)).map(|o| o.object)
}

/// The region's half size for the pointer at `point`: a circle through it, or a rectangle with a
/// corner on it. Never quite nothing, so a click on the centre still fixes a region.
fn half_to(rectangle: bool, centre: Vec2, point: Vec2) -> Vec2 {
    const LEAST_MM: f64 = 0.5;
    let d = point - centre;
    if rectangle { Vec2::new(d.x.abs().max(LEAST_MM), d.y.abs().max(LEAST_MM)) } else { Vec2::new(d.len().max(LEAST_MM), d.len().max(LEAST_MM)) }
}

/// The `drawing.view.detail` parameters for a region at `centre` of `half` size, on the sheet,
/// placed at `at`.
pub(crate) fn params(parent: u64, rectangle: bool, centre: Vec2, half: Vec2, at: Vec2) -> serde_json::Value {
    let boundary = if rectangle {
        json!({"rectangle": {"min": [centre.x - half.x, centre.y - half.y], "max": [centre.x + half.x, centre.y + half.y]}})
    } else {
        json!({"circle": {"centre": [centre.x, centre.y], "radius": half.x}})
    };
    json!({"parent": ids::encode(parent), "boundary_mm": boundary, "place": {"at": [at.x, at.y]}})
}

/// Draws a region of `half` size round `centre`, a circle or a rectangle, in the preview colour.
fn outline(painter: &egui::Painter, at: OnScreen, rectangle: bool, centre: Vec2, half: Vec2) {
    let t = Tokens::get();
    let stroke = Stroke::new(1.5, t.accent);
    if rectangle {
        let (a, b) = (at.screen(centre - half), at.screen(centre + half));
        painter.rect_stroke(egui::Rect::from_two_pos(a, b), 0.0, stroke, egui::StrokeKind::Middle);
    } else {
        let c: Pos2 = at.screen(centre);
        let r = (at.screen(centre + Vec2::new(half.x, 0.0)).x - c.x).abs();
        painter.circle_stroke(c, r, stroke);
    }
}

/// Starts the tool again when `sheet` isn't the one its clicks were on, keeping the shape: clicks on
/// one sheet never join clicks on another. The sheet page calls it every frame the tool is in hand,
/// wherever the pointer is, so a visit to another sheet and back starts again too.
pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    let draft = app.drawing_workspace.detail.unwrap_or_default();
    if draft.sheet != Some(sheet) {
        app.drawing_workspace.detail = Some(Draft { rectangle: draft.rectangle, sheet: Some(sheet), ..Draft::default() });
    }
}

/// The tool on the sheet, the pointer at `point`: its preview, and what a click does. The last
/// click opens the new view's card.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, objects: &[SheetObject], sheet: u64, point: Vec2, clicked: bool) {
    follow_sheet(app, sheet);
    let mut draft = app.drawing_workspace.detail.unwrap_or_default();
    match (draft.centre, draft.half) {
        (None, _) => {
            if clicked {
                match view_at(objects, point) {
                    Some(view) => draft.centre = Some((view, point)),
                    None => app.set_status(tr!("ui.drawing_detail.pick_view"), true),
                }
            }
        }
        (Some((_, centre)), None) => {
            let half = half_to(draft.rectangle, centre, point);
            outline(painter, at, draft.rectangle, centre, half);
            if clicked {
                draft.half = Some(half);
            }
        }
        (Some((parent, centre)), Some(half)) => {
            outline(painter, at, draft.rectangle, centre, half);
            // The detail at twice its parent's scale, as the command makes it, where it would go.
            outline(painter, at, draft.rectangle, point, half * 2.0);
            if clicked {
                match app.run("drawing.view.detail", params(parent, draft.rectangle, centre, half, point)) {
                    Ok(made) => {
                        super::close_panel(app);
                        app.drawing_workspace.options = made["view"].as_str().and_then(ids::decode).map(|view| Tool::Detail(Some(view)));
                        return;
                    }
                    Err(error) => super::say_refused(app, "drawing.view.detail", &error),
                }
            }
        }
    }
    app.drawing_workspace.detail = Some(draft);
}

/// Whether `view` is a detail view of the open drawing.
pub(super) fn is_detail(app: &SolveApp, view: u64) -> bool {
    saved(app, view).is_some()
}

#[derive(Clone, Copy, PartialEq)]
struct DetailSettings {
    boundary: DetailBoundary,
    border: bool,
    show_location: bool,
}

/// Detail view `view`'s saved settings, when it is still a detail view.
fn saved(app: &SolveApp, view: u64) -> Option<DetailSettings> {
    let view = app.session.drawing("drawing.inspect").ok()?.view(view)?;
    let ViewKind::Detail { boundary, border, .. } = view.kind else { return None };
    Some(DetailSettings { boundary, border, show_location: view.label.as_ref().is_some_and(|label| label.show_location) })
}

/// The tool's card, or detail view `view`'s while it is edited: drawn every frame either is open
/// ([`crate::drawing_detail_tool_panel`] builds them).
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context, view: Option<u64>) {
    match view {
        None => placing(app, ctx),
        Some(view) => editing(app, ctx, view),
    }
}

/// The tool's card: the shape, which changes the region still being drawn (never one already
/// fixed), and what the next click does. Finish, like Cancel, puts the tool away.
fn placing(app: &mut SolveApp, ctx: &egui::Context) {
    let mut draft = app.drawing_workspace.detail.unwrap_or_default();
    let step = match (draft.centre, draft.half) {
        (None, _) => "ui.drawing_detail.step_centre",
        (Some(_), None) => "ui.drawing_detail.step_size",
        (Some(_), Some(_)) => "ui.drawing_detail.step_place",
    };
    let mut shape = usize::from(draft.rectangle);
    let answer = crate::drawing_detail_tool_panel::placing(app, ctx, &mut shape, step);
    if draft.half.is_none() {
        draft.rectangle = shape == 1;
    }
    app.drawing_workspace.detail = Some(draft);
    if answer.is_some() {
        super::close_panel(app);
    }
}

/// Detail view `view`'s card. It reads the view again whenever a saved setting changes
/// (an Apply, an undo), so OK never writes back a value the view no longer has.
fn editing(app: &mut SolveApp, ctx: &egui::Context, view: u64) {
    let Some(read) = saved(app, view) else {
        super::close_panel(app);
        return;
    };
    let mut edit =
        app.drawing_workspace.detail_edit.take().filter(|edit| edit.view == view && edit.read == read).unwrap_or_else(|| DetailEdit::of(view, read));
    let mut settings = false;
    let answer = edit.show(app, ctx, &mut settings);
    if answer == Some(Action::Cancel) {
        super::close_panel(app);
        return;
    }
    if matches!(answer, Some(Action::Ok | Action::Apply))
        && let Some(set) = edit.set()
        && let Err(error) = app.run("drawing.view.edit", json!({"view": ids::encode(view), "set": set}))
    {
        super::say_refused(app, "drawing.view.edit", &error);
        app.drawing_workspace.detail_edit = Some(edit);
        return;
    }
    if answer == Some(Action::Ok) {
        super::close_panel(app);
    } else if settings {
        // The view's other settings: Edit View, in the drawing's panel. Unsaved typing is dropped,
        // as Cancel drops it.
        super::close_panel(app);
        app.drawing_workspace.options = Some(Tool::Edit(Some(view)));
    } else {
        app.drawing_workspace.detail_edit = Some(edit);
    }
}

/// A detail view's settings as its card edits them, including the region typed on the parent's plane.
pub(super) struct DetailEdit {
    view: u64,
    /// The settings as saved when the card read them.
    read: DetailSettings,
    region: RegionRows,
    /// The rows as the card first showed them: while they still read so, the region is left as it
    /// is, since centre and size read back into corners need not give the same numbers.
    shown: RegionRows,
    border: bool,
    show_location: bool,
}

#[derive(Clone, PartialEq)]
struct RegionRows {
    circle: bool,
    /// The centre's X and Y.
    centre: [String; 2],
    /// A circle's radius (twice: the second unused), or a rectangle's width and height.
    size: [String; 2],
}

impl RegionRows {
    fn of(boundary: DetailBoundary) -> RegionRows {
        let (circle, centre, size) = match boundary {
            DetailBoundary::Circle { centre, radius } => (true, centre, [radius, radius]),
            DetailBoundary::Rectangle { min, max } => (false, [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5], [max[0] - min[0], max[1] - min[1]]),
        };
        // As the break card shows its numbers: the shortest text that reads back as the value, so a
        // region placed by clicks shows 18, not 18.00000599470451.
        let text = |v: f64| egui::emath::format_with_decimals_in_range(v, 0..=6);
        RegionRows { circle, centre: centre.map(text), size: size.map(text) }
    }

    /// The region as typed; none while a number doesn't read or the region isn't one
    /// ([`DetailBoundary::geometry`], the rule `drawing.view.edit` keeps).
    fn boundary(&self) -> Option<DetailBoundary> {
        let [x, y] = [parse_number(&self.centre[0])?, parse_number(&self.centre[1])?];
        let [a, b] = [parse_number(&self.size[0])?, parse_number(&self.size[1])?];
        let typed = if self.circle {
            DetailBoundary::Circle { centre: [x, y], radius: a }
        } else {
            DetailBoundary::Rectangle { min: [x - a * 0.5, y - b * 0.5], max: [x + a * 0.5, y + b * 0.5] }
        };
        typed.geometry().is_ok().then_some(typed)
    }
}

impl DetailEdit {
    fn of(view: u64, read: DetailSettings) -> DetailEdit {
        let region = RegionRows::of(read.boundary);
        DetailEdit { view, read, shown: region.clone(), region, border: read.border, show_location: read.show_location }
    }

    /// The region to save: none while the rows read as first shown, or don't read.
    fn changed(&self) -> Option<DetailBoundary> {
        (self.region != self.shown).then(|| self.region.boundary()).flatten()
    }

    /// The `drawing.view.edit` changes the card holds; none when it holds none.
    fn set(&self) -> Option<serde_json::Value> {
        let mut set = serde_json::Map::new();
        if let Some(typed) = self.changed().filter(|typed| *typed != self.read.boundary) {
            set.insert("boundary".into(), json!(typed));
        }
        if self.border != self.read.border {
            set.insert("border".into(), json!(self.border));
        }
        if self.show_location != self.read.show_location {
            set.insert("label".into(), json!({"show_location": self.show_location}));
        }
        (!set.is_empty()).then_some(serde_json::Value::Object(set))
    }

    /// Draws the card this frame and returns the button pressed. Switching the shape keeps the
    /// centre and size ([`DetailBoundary::switched`]).
    fn show(&mut self, app: &mut SolveApp, ctx: &egui::Context, settings: &mut bool) -> Option<Action> {
        let valid = self.region.boundary().is_some();
        let mut shape = usize::from(!self.region.circle);
        let circle = self.region.circle;
        let RegionRows { centre: [x, y], size: [a, b], .. } = &mut self.region;
        let rows = crate::drawing_detail_tool_panel::Rows {
            shape: &mut shape,
            circle,
            centre: [x, y],
            size: [a, b],
            border: &mut self.border,
            show_location: &mut self.show_location,
            settings,
        };
        let answer = crate::drawing_detail_tool_panel::editing(app, ctx, valid, rows);
        if (shape == 0) != circle
            && let Some(typed) = self.region.boundary()
        {
            self.region = RegionRows::of(typed.switched());
        }
        answer
    }
}

/// What each number field here reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    let region = |circle| RegionRows { circle, centre: [typed.into(), typed.into()], size: [typed.into(), typed.into()] }.boundary();
    let mut read = match region(true) {
        Some(DetailBoundary::Circle { centre: [x, y], radius }) => vec![("centre X", Some(x)), ("centre Y", Some(y)), ("radius", Some(radius))],
        _ => vec![("circle", None)],
    };
    read.push(match region(false) {
        Some(DetailBoundary::Rectangle { min, max }) => ("height", Some(max[1] - min[1])),
        _ => ("height", None),
    });
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// The region's rows take a decimal comma, as the other number fields do (#1347).
    #[test]
    fn a_region_typed_with_decimal_commas_is_the_one_typed_with_points() {
        let rows = |circle: bool, texts: [&str; 4]| {
            let [x, y, a, b] = texts.map(str::to_owned);
            RegionRows { circle, centre: [x, y], size: [a, b] }.boundary()
        };
        for circle in [true, false] {
            let points = rows(circle, ["1.5", "-2.25", "10.5", "4.5"]);
            assert!(points.is_some());
            assert_eq!(rows(circle, ["1,5", "-2,25", "10,5", "4,5"]), points);
            assert_eq!(rows(circle, ["1.234,5", "0", "10", "10"]), None, "a comma beside a point is not guessed at");
        }
    }

    /// Detail View on the ribbon opens its panel; a click inside the front view, a click 10 mm away
    /// and a click beside the sheet's views make a detail of the front view, a circle of 10 mm on
    /// the sheet round the first click, placed at the third, and the tool is put away.
    #[test]
    fn three_clicks_make_a_detail_view() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
        let front = ids::decode(made["view"].as_str().unwrap()).unwrap();
        h.frames(6);
        h.app.ui.tab = "DRAWING LAYOUT".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.view.detail.planned"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Detail(None)));
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sheet = d.sheets[0].id;
        let objects = solidcraft_engine::drawing_scene::build(&h.app.session, &d, sheet).unwrap().objects;
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let centre = Vec2::new(150.0, 150.0);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, centre, true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, centre + Vec2::new(10.0, 0.0), true);
        assert_eq!(h.app.drawing_workspace.detail.and_then(|d| d.half), Some(Vec2::new(10.0, 10.0)));
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(300.0, 100.0), true);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let detail =
            d.views.iter().find(|v| matches!(v.kind, solidcraft_engine::doc::drawing::view::ViewKind::Detail { parent, .. } if parent == front));
        let detail = detail.map(|view| view.id);
        assert!(detail.is_some(), "a detail of the front view");
        assert_eq!(h.app.drawing_workspace.options, detail.map(|view| Tool::Detail(Some(view))), "the tool gives way to the new view's card");
        assert_eq!(h.app.drawing_workspace.detail, None, "with no clicks left over");
        // Begun on one sheet, the tool starts again on another: no region joins a point there.
        h.step(&json!({"click":{"handle":"button:drawing.view.detail.planned"}})).unwrap();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, centre, true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet + 1, centre + Vec2::new(10.0, 0.0), false);
        assert_eq!(h.app.drawing_workspace.detail.map(|d| (d.centre, d.half, d.sheet)), Some((None, None, Some(sheet + 1))));
        // A region fixed on one sheet, a visit to another with the pointer off its paper, and back:
        // the tool starts again.
        on_sheet(&mut h.app, &painter, at, &objects, sheet, centre, true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, centre + Vec2::new(10.0, 0.0), true);
        follow_sheet(&mut h.app, sheet + 1);
        follow_sheet(&mut h.app, sheet);
        assert_eq!(h.app.drawing_workspace.detail.map(|d| (d.centre, d.half)), Some((None, None)));
    }

    /// Esc after the centre is picked puts the tool away with its clicks: Detail View started again
    /// asks for a centre, and no region grows from the old one (#22094).
    #[test]
    fn esc_forgets_the_centre_so_the_next_start_asks_again() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":50,"height":20})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
        h.frames(6);
        h.app.ui.tab = "DRAWING LAYOUT".into();
        h.frames(4);
        h.step(&json!({"click":{"handle":"button:drawing.view.detail.planned"}})).unwrap();
        h.frames(2);
        let d = h.app.session.drawing("drawing.inspect").unwrap().clone();
        let sheet = d.sheets[0].id;
        let objects = solidcraft_engine::drawing_scene::build(&h.app.session, &d, sheet).unwrap().objects;
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        on_sheet(&mut h.app, &painter, OnScreen::for_test(), &objects, sheet, Vec2::new(150.0, 150.0), true);
        assert!(h.app.drawing_workspace.detail.and_then(|d| d.centre).is_some(), "the click inside the view picks a centre");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, None, "Esc puts the tool away");
        h.step(&json!({"click":{"handle":"button:drawing.view.detail.planned"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.drawing_workspace.options, Some(Tool::Detail(None)));
        assert_eq!(h.app.drawing_workspace.detail.and_then(|d| d.centre), None, "started again, the tool asks for a centre");
    }

    /// The parameters: a circle by its centre and radius, a rectangle by its corners, both on the
    /// sheet, and the place.
    #[test]
    fn each_shape_gives_its_region_on_the_sheet() {
        let (c, h, at) = (Vec2::new(10.0, 20.0), Vec2::new(3.0, 2.0), Vec2::new(50.0, 60.0));
        let id = ids::encode(7);
        assert_eq!(
            params(7, false, c, Vec2::new(3.0, 3.0), at),
            json!({"parent": id, "boundary_mm": {"circle": {"centre": [10.0, 20.0], "radius": 3.0}}, "place": {"at": [50.0, 60.0]}})
        );
        assert_eq!(
            params(7, true, c, h, at),
            json!({"parent": id, "boundary_mm": {"rectangle": {"min": [7.0, 18.0], "max": [13.0, 22.0]}}, "place": {"at": [50.0, 60.0]}})
        );
        assert_eq!(half_to(false, c, c), Vec2::new(0.5, 0.5), "a region is never nothing");
        assert_eq!(half_to(true, c, Vec2::new(14.0, 17.0)), Vec2::new(4.0, 3.0));
    }

    /// The card leaves a region alone until a region row changes: centre and size read back into
    /// corners need not give the same numbers (0.1 comes back as 0.10000000000000002).
    #[test]
    fn a_detail_region_is_saved_only_when_its_rows_change() {
        let shown = DetailBoundary::Rectangle { min: [0.1, 0.0], max: [0.3, 1.0] };
        let mut edit = DetailEdit::of(1, DetailSettings { boundary: shown, border: false, show_location: false });
        assert_eq!((edit.changed(), edit.set()), (None, None), "untouched");
        edit.show_location = true;
        assert_eq!(edit.set(), Some(json!({"label": {"show_location": true}})), "locations leave the region and border alone");
        edit.show_location = false;
        edit.border = true;
        assert_eq!(edit.changed(), None, "the border alone leaves the region");
        assert_eq!(edit.set(), Some(json!({"border": true})));
        edit.region.size[0] = "0.4".into();
        assert_eq!(edit.changed(), Some(DetailBoundary::Rectangle { min: [0.0, 0.0], max: [0.4, 1.0] }));
        edit.region.centre[1] = "1".into();
        assert_eq!(edit.changed(), Some(DetailBoundary::Rectangle { min: [0.0, 0.5], max: [0.4, 1.5] }), "Y moves only the centre's Y");
    }

    /// A region `drawing.view.edit` refuses doesn't read, so Apply and OK stay off for it: no size,
    /// and any box, X and Y included, that isn't a finite number.
    #[test]
    fn a_detail_region_of_no_size_does_not_read() {
        let mut rows = RegionRows::of(DetailBoundary::Circle { centre: [0.0, 0.0], radius: 5.0 });
        assert_eq!(rows.centre, ["0", "0"].map(String::from));
        for radius in ["0", "-1"] {
            rows.size[0] = radius.into();
            assert_eq!(rows.boundary(), None, "radius {radius}");
        }
        let mut rows = RegionRows::of(DetailBoundary::Rectangle { min: [0.0, 0.0], max: [4.0, 2.0] });
        rows.size[1] = "0".into();
        assert_eq!(rows.boundary(), None, "no height");
        for axis in 0..2 {
            for typed in ["", "abc", "1e400", "NaN", "inf"] {
                let mut rows = RegionRows::of(DetailBoundary::Circle { centre: [1.0, 2.0], radius: 5.0 });
                rows.centre[axis] = typed.into();
                assert_eq!(rows.boundary(), None, "centre {axis} {typed:?}");
            }
        }
    }

    /// A region placed by clicks comes back from paper with float noise; its rows show the short
    /// number it reads as, an exact value keeps its digits, and OK on the untouched card saves nothing.
    #[test]
    fn a_clicked_detail_region_shows_short_numbers_and_saves_nothing_untouched() {
        let clicked = DetailBoundary::Circle { centre: [109.99999458675086, 30.00000179454267], radius: 18.00000599470451 };
        let edit = DetailEdit::of(7, DetailSettings { boundary: clicked, border: false, show_location: false });
        assert_eq!((edit.region.centre.clone(), edit.region.size.clone()), (["110", "30"].map(String::from), ["18", "18"].map(String::from)));
        assert_eq!(edit.set(), None, "the untouched card saves nothing");
        let exact = RegionRows::of(DetailBoundary::Rectangle { min: [-1.25, 0.0], max: [11.25, 4.5] });
        assert_eq!((exact.centre, exact.size), (["5", "2.25"].map(String::from), ["12.5", "4.5"].map(String::from)));
    }
}
