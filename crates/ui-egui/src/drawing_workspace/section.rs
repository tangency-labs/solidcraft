//! The Section View tool (Drawing › Layout › Views › Section View, #19019): three clicks on the
//! sheet. The first, on or beside a view, starts the cutting line and picks that view; the line
//! follows the pointer (Shift keeps it horizontal or vertical) and the second click ends it; the
//! third click, on one side of the line, says where the section goes. The arrows then look away from
//! that side in third angle and towards it in first, so the drawing's own placement puts the
//! section there, lined up with its parent (`drawing.view.section` with `line_mm`, one undo step).
//! With Half chosen in the panel, the second click is where the line turns and the third where it
//! ends, held square to its first part; a half line turns away from its arrows, so the turn gives
//! them. Esc, like every tool's, puts the tool away; nothing is made until the last click.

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
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Draft {
    pub(crate) profiles_only: bool,
    /// The limited depth in millimetres, as typed; `None` for no limit.
    pub(crate) depth: Option<String>,
    pub(crate) component_choices: Option<(u64, Vec<ComponentChoice>)>,
    /// The view picked, and the line's first point on the sheet.
    pub(crate) start: Option<(u64, Vec2)>,
    /// The line's last point on the sheet, once fixed.
    pub(crate) end: Option<Vec2>,
    /// The sheet the clicks are on: another sheet shown starts the tool again.
    pub(crate) sheet: Option<u64>,
    /// The view chosen before the tool started, from its right-click menu: the first click starts
    /// that view's line wherever it is.
    pub(crate) parent: Option<u64>,
    /// Half chosen in the panel: the second click is the line's turn and the third its end.
    pub(crate) half: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComponentChoice {
    path: Vec<u64>,
    label: String,
    cut: bool,
}

/// The depth typed: a number of millimetres above zero, with or without its unit.
fn depth_mm(typed: &str) -> Option<f64> {
    let typed = typed.trim();
    typed.strip_suffix("mm").unwrap_or(typed).trim().parse().ok().filter(|depth: &f64| depth.is_finite() && *depth > 0.0)
}

fn components(app: &mut SolveApp, parent: u64) -> Option<Vec<ComponentChoice>> {
    let read = app.session.execute("drawing.view.inspect", &json!({"view": ids::encode(parent)})).ok()?;
    let mut paths = std::collections::BTreeSet::new();
    for body in read["bodies"].as_array()? {
        if body["drawn"].as_bool() == Some(true) {
            let path: Vec<u64> = serde_json::from_value(body["path"].clone()).ok()?;
            paths.extend((1..=path.len()).map(|n| path[..n].to_vec()));
        }
    }
    let mut choices: Vec<_> = paths
        .into_iter()
        .map(|path| {
            let names: Vec<_> = (1..=path.len())
                .map(|n| app.session.occurrence_placement(&path[..n]).map(|p| p.name).unwrap_or_else(|_| path[n - 1].to_string()))
                .collect();
            ComponentChoice { label: names.join(" / "), path, cut: true }
        })
        .collect();
    tell_apart(&mut choices);
    Some(choices)
}

/// Adds the ids of its placements to every label that more than one choice has: the whole path, as
/// two copies of a part hold its children under the same ids.
fn tell_apart(choices: &mut [ComponentChoice]) {
    let mut label_counts = std::collections::BTreeMap::new();
    for choice in choices.iter() {
        *label_counts.entry(choice.label.clone()).or_insert(0usize) += 1;
    }
    for choice in choices {
        if label_counts.get(&choice.label).copied().unwrap_or_default() > 1 {
            let path: Vec<_> = choice.path.iter().map(|&id| ids::encode(id)).collect();
            choice.label = format!("{} ({})", choice.label, path.join(" / "));
        }
    }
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

/// The `drawing.view.section` parameters for a section of `parent` of `kind` (`"full"` or `"half"`)
/// through `points` on the sheet.
pub(crate) fn params(parent: u64, kind: &str, points: &[Vec2], arrows: &str) -> serde_json::Value {
    let points: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    json!({"parent": ids::encode(parent), "line_mm": {"kind": kind, "points": points, "arrows": arrows}})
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
    if app.drawing_workspace.section.as_ref().and_then(|draft| draft.sheet) != Some(sheet) {
        let old = app.drawing_workspace.section.take().unwrap_or_default();
        app.drawing_workspace.section =
            Some(Draft { sheet: Some(sheet), half: old.half, profiles_only: old.profiles_only, depth: old.depth, ..Draft::default() });
    }
}

/// The tool on the sheet, the pointer at `point`: its preview, and what a click does.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, objects: &[SheetObject], sheet: u64, point: Vec2, clicked: bool) {
    follow_sheet(app, sheet);
    let mut draft = app.drawing_workspace.section.take().unwrap_or_default();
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
            preview(painter, at, SectionKind::Full, &[a, b], None);
            if clicked && a.dist(b) >= LEAST_MM {
                draft.end = Some(b);
            }
        }
        (Some((parent, a)), Some(b)) => {
            let (kind, points, arrows) = if draft.half {
                let c = square_end(a, b, point);
                (SectionKind::Half, vec![a, b, c], arrows_from_turn(a, b, c))
            } else {
                let projection = app.session.drawing("drawing.inspect").map_or(Projection::Third, |d| d.projection);
                (SectionKind::Full, vec![a, b], arrows_for(a, b, point, projection))
            };
            // A half line's last part of no length isn't ended, as its first part isn't.
            let long_enough = points.windows(2).all(|pair| pair[0].dist(pair[1]) >= LEAST_MM);
            preview(painter, at, kind, &points, long_enough.then_some(arrows));
            let depth = draft.depth.as_deref().filter(|_| !draft.half).map(depth_mm);
            if clicked && long_enough && depth == Some(None) {
                app.set_status(tr!("urdf.positive_number"), true);
            } else if clicked && long_enough {
                let kind_name = if draft.half { "half" } else { "full" };
                let mut request = params(parent, kind_name, &points, arrows);
                if !draft.half && draft.profiles_only {
                    request["profiles_only"] = json!(true);
                }
                if let Some(depth) = depth.flatten() {
                    request["depth_mm"] = json!(depth);
                }
                if !draft.half
                    && let Some((owner, choices)) = &draft.component_choices
                    && *owner == parent
                {
                    request["excluded_occurrences"] = json!(choices.iter().filter(|c| !c.cut).map(|c| &c.path).collect::<Vec<_>>());
                }
                match app.run("drawing.view.section", request) {
                    Ok(_) => {
                        app.drawing_workspace.section = None;
                        super::close_panel(app);
                        return;
                    }
                    // A refused line is drawn again, for the same view: sent as it is, it would
                    // only be refused again. The status names the tool, as the command's own does.
                    Err(error) => {
                        app.set_status(crate::friendly_error("drawing.view.section", &error), true);
                        draft.start = None;
                        draft.end = None;
                    }
                }
            }
        }
    }
    app.drawing_workspace.section = Some(draft);
}

/// The right panel: what the next click does. True when it closes.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let mut draft = app.drawing_workspace.section.take().unwrap_or_default();
    if let Some(parent) = draft.start.map(|s| s.0).or(draft.parent)
        && draft.component_choices.as_ref().map(|(owner, _)| *owner) != Some(parent)
    {
        // A view that can't be read has no choices: it isn't asked again every frame.
        draft.component_choices = Some((parent, components(app, parent).unwrap_or_default()));
    }
    let cancel = super::inset(ui, |ui| {
        let mut kind = usize::from(draft.half);
        let labels = [tr!("ui.drawing_section.full"), tr!("ui.drawing_section.half")];
        ui_kit::choice_row(ui, tr!("ui.drawing_section.kind"), "drawing:section:kind", &mut kind, &labels);
        draft.half = kind == 1;
        let step = match (draft.start, draft.end, draft.half) {
            (None, _, _) => "ui.drawing_section.step_start",
            (Some(_), None, false) => "ui.drawing_section.step_end",
            (Some(_), None, true) => "ui.drawing_section.step_turn",
            (Some(_), Some(_), false) => "ui.drawing_section.step_side",
            (Some(_), Some(_), true) => "ui.drawing_section.step_half_end",
        };
        ui_kit::text(ui, tr(step), ui_kit::Text::Note(step));
        if !draft.half {
            let before = if draft.profiles_only { 2 } else { usize::from(draft.depth.is_some()) };
            let mut chosen = before;
            let labels = [tr!("ui.drawing_section.full_depth"), tr!("ui.drawing_section.finite_depth"), tr!("ui.drawing_section.profiles_only")];
            ui_kit::choice_row(ui, tr!("ui.depth"), "drawing:section:depth", &mut chosen, &labels);
            if chosen != before {
                draft.profiles_only = chosen == 2;
                draft.depth = (chosen == 1).then(|| "10 mm".to_owned());
            }
            if let Some(depth) = &mut draft.depth {
                let warning = depth_mm(depth).is_none().then(|| tr!("urdf.positive_number"));
                ui_kit::checked_row(ui, tr!("ui.drawing_section.finite_depth"), depth, "mm", warning);
            }
            if let Some((_, choices)) = &mut draft.component_choices
                && !choices.is_empty()
            {
                ui.label(tr!("ui.drawing_section.components_to_cut"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    let mut excluded = Vec::<Vec<u64>>::new();
                    for choice in choices {
                        let inherited = excluded.iter().any(|path| choice.path.starts_with(path));
                        let mut cut = !inherited && choice.cut;
                        ui.push_id(&choice.path, |ui| {
                            if ui.add_enabled_ui(!inherited, |ui| ui_kit::checkbox(ui, &choice.label, &mut cut)).inner.changed() {
                                choice.cut = cut;
                            }
                        });
                        if !choice.cut {
                            excluded.push(choice.path.clone());
                        }
                    }
                });
            }
        }
        ui.separator();
        ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal).clicked()
    });
    app.drawing_workspace.section = (!cancel).then_some(draft);
    cancel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use solidcraft_engine::doc::drawing::view::ViewKind;

    #[test]
    fn copied_components_have_independent_section_choices() {
        let mut s = solidcraft_engine_app::session();
        let first = s.execute("component.create", &json!({"name":"Pin"})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length":20,"width":10,"height":10})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        let second = s.execute("occurrence.copy", &json!({"component":"Pin","translate":[30,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        let v = s.execute("drawing.view.base", &json!({"sheet":"Sheet 1","view":"front","scale":"1:1","position_mm":[150,150]})).unwrap();
        let parent = ids::decode(v["view"].as_str().unwrap()).unwrap();
        let mut app = SolveApp::new(s, crate::Services::default());
        let mut choices = components(&mut app, parent).unwrap();
        assert_eq!(choices.len(), 2);
        choices.iter_mut().find(|c| c.path == [second]).unwrap().cut = false;
        assert!(choices.iter().find(|c| c.path == [first]).unwrap().cut);
        let sheet = app.session.drawing("drawing.inspect").unwrap().sheets[0].id;
        app.drawing_workspace.section = Some(Draft {
            start: Some((parent, Vec2::new(100.0, 150.0))),
            end: Some(Vec2::new(200.0, 150.0)),
            sheet: Some(sheet),
            component_choices: Some((parent, choices)),
            ..Draft::default()
        });
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        on_sheet(&mut app, &painter, OnScreen::for_test(), &[], sheet, Vec2::new(150.0, 190.0), true);
        let drawing = app.session.drawing("drawing.inspect").unwrap();
        let id = drawing.views.iter().find(|v| matches!(v.kind, ViewKind::Section { .. })).unwrap().id;
        use solidcraft_engine::drawing_view;
        let view = drawing_view::drawn_view(&app.session, drawing, id).unwrap();
        let cut = view.cut.as_ref().unwrap();
        assert_eq!(cut.line.excluded_occurrences(), &[vec![second]]);
        let shown = drawing_view::shown(&app.session);
        let (set, extents) = drawing_view::measured(&shown, &view).unwrap();
        assert!(set.bodies.iter().any(|b| b.path == [second]), "the excluded pin remains visible");
        let frame = drawing_view::view_frame(&view, &extents.model, Vec2::ZERO, "test").unwrap();
        let hatch = drawing_view::hatches(&set, cut, &frame, view.line_group.value);
        assert!(hatch.refused.is_empty() && hatch.doubted.is_empty());
        assert_eq!(hatch.bodies.len(), 1);
        assert_eq!(set.bodies[hatch.bodies[0].shown].path, [first]);
        assert!(!hatch.bodies[0].strokes.is_empty());
        app.run("drawing.view.edit", json!({"view": ids::encode(id), "set": {"depth_mm": 2.0}})).unwrap();
        let drawing = app.session.drawing("drawing.inspect").unwrap();
        let view = drawing_view::drawn_view(&app.session, drawing, id).unwrap();
        assert!(!view.cut.as_ref().unwrap().line.profiles_only());
        let (set, extents) = drawing_view::measured(&shown, &view).unwrap();
        let height = |path: u64| {
            let shown = set.bodies.iter().find(|b| b.path == [path]).unwrap();
            let bounds = set.body(shown).unwrap().body.exact_bounds().unwrap();
            bounds.max.z - bounds.min.z
        };
        assert!((height(first) - 2.0).abs() < 1e-6);
        assert!((height(second) - 10.0).abs() < 1e-6);
        let frame = drawing_view::view_frame(&view, &extents.model, Vec2::ZERO, "test").unwrap();
        let hatch = drawing_view::hatches(&set, view.cut.as_ref().unwrap(), &frame, view.line_group.value);
        assert_eq!(hatch.bodies.len(), 1);
        assert_eq!(set.bodies[hatch.bodies[0].shown].path, [first]);
        let excluded = set.bodies.iter().find(|b| b.path == [second]).unwrap();
        let excluded_faces = set.body(excluded).unwrap().body.face_count();
        assert_eq!(excluded_faces, 6);
        app.run("drawing.view.edit", json!({"view": ids::encode(id), "set": {"profiles_only": true}})).unwrap();
        let drawing = app.session.drawing("drawing.inspect").unwrap();
        let view = drawing_view::drawn_view(&app.session, drawing, id).unwrap();
        let (set, extents) = drawing_view::measured(&shown, &view).unwrap();
        let excluded = set.bodies.iter().find(|b| b.path == [second]).unwrap();
        assert_eq!(set.body(excluded).unwrap().body.face_count(), excluded_faces);
        let included = set.bodies.iter().find(|b| b.path == [first]).unwrap();
        assert_eq!(set.body(included).unwrap().body.face_count(), 1);
        let frame = drawing_view::view_frame(&view, &extents.model, Vec2::ZERO, "test").unwrap();
        let hatch = drawing_view::hatches(&set, view.cut.as_ref().unwrap(), &frame, view.line_group.value);
        assert_eq!(hatch.bodies.len(), 1);
        assert_eq!(set.bodies[hatch.bodies[0].shown].path, [first]);
        assert!(!hatch.bodies[0].strokes.is_empty());
    }

    /// A part under two placements with one name: the placements' ids tell the two rows apart, as
    /// the part's own id is the same in both. A label of its own stays as it is.
    #[test]
    fn choices_with_one_name_are_told_apart_by_their_whole_path() {
        let choice = |path: &[u64], label: &str| ComponentChoice { path: path.to_vec(), label: label.into(), cut: true };
        let mut choices = [choice(&[2, 7], "Arm / Pin"), choice(&[3, 7], "Arm / Pin"), choice(&[4], "Base")];
        tell_apart(&mut choices);
        let id = ids::encode;
        assert_eq!(choices[0].label, format!("Arm / Pin ({} / {})", id(2), id(7)));
        assert_eq!(choices[1].label, format!("Arm / Pin ({} / {})", id(3), id(7)));
        assert_eq!(choices[2].label, "Base");
    }

    #[test]
    fn a_typed_depth_is_a_positive_number_of_millimetres() {
        for (typed, depth) in [("10 mm", Some(10.0)), (" 2.5 ", Some(2.5)), ("3mm", Some(3.0))] {
            assert_eq!(depth_mm(typed), depth, "{typed}");
        }
        for typed in ["", "mm", "0", "-1 mm", "inf", "NaN", "10mmmm", "ten"] {
            assert_eq!(depth_mm(typed), None, "{typed}");
        }
    }

    /// The depth typed goes into the view; one that isn't a depth makes no view and keeps the line,
    /// so only the number needs typing again.
    #[test]
    fn a_section_is_made_with_the_depth_typed_and_not_without_one() {
        let (mut h, sheet, front, objects) = front_view();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        let draft = Draft {
            start: Some((front, Vec2::new(110.0, 150.0))),
            end: Some(Vec2::new(190.0, 150.0)),
            sheet: Some(sheet),
            depth: Some("0".into()),
            ..Draft::default()
        };
        h.app.drawing_workspace.section = Some(draft.clone());
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 200.0), true);
        let sections = |h: &Harness| {
            let drawing = h.app.session.drawing("drawing.inspect").unwrap();
            let made = drawing.views.iter().filter(|v| matches!(v.kind, ViewKind::Section { .. }));
            made.map(|v| {
                let view = solidcraft_engine::drawing_view::drawn_view(&h.app.session, drawing, v.id).unwrap();
                view.cut.as_ref().unwrap().line.depth_mm()
            })
            .collect::<Vec<_>>()
        };
        assert!(sections(&h).is_empty(), "no view with a depth of nothing");
        assert_eq!(h.app.drawing_workspace.section.as_ref(), Some(&draft));
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        h.app.drawing_workspace.section = Some(Draft { depth: Some("4 mm".into()), ..draft });
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(150.0, 200.0), true);
        assert_eq!(sections(&h), [Some(4.0)]);
    }

    /// The view's components are read once, also when they can't be read.
    #[test]
    fn a_view_that_cannot_be_read_is_asked_once() {
        let (mut h, sheet, ..) = front_view();
        h.app.drawing_workspace.section = Some(Draft { parent: Some(u64::MAX), sheet: Some(sheet), ..Draft::default() });
        egui::__run_test_ui(|ui| {
            panel(&mut h.app, ui);
        });
        assert_eq!(h.app.drawing_workspace.section.as_ref().and_then(|d| d.component_choices.clone()), Some((u64::MAX, Vec::new())));
    }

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
        assert_eq!(h.app.drawing_workspace.section.as_ref().and_then(|d| d.end), Some(Vec2::new(190.0, 150.0)));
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
        assert_eq!(h.app.drawing_workspace.section.as_ref().and_then(|d| d.start), Some((front, Vec2::new(20.0, 150.0))));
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
        let draft = h.app.drawing_workspace.section.as_ref().unwrap();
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
        h.app.drawing_workspace.section = h.app.drawing_workspace.section.take().map(|d| Draft { half: true, ..d });
        follow_sheet(&mut h.app, sheet + 1);
        follow_sheet(&mut h.app, sheet);
        assert!(h.app.drawing_workspace.section.as_ref().is_some_and(|d| d.half), "kept when the tool starts again");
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

    /// The line starts only on or near a view; a second click on the first point ends nothing; and
    /// a line begun on one sheet starts again on another.
    #[test]
    fn the_line_starts_near_a_view_and_never_has_no_length() {
        let (mut h, sheet, _, objects) = front_view();
        h.step(&json!({"click":{"handle":"button:drawing.view.section.planned"}})).unwrap();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), egui::Rect::EVERYTHING);
        let at = OnScreen::for_test();
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(20.0, 20.0), true);
        assert_eq!(h.app.drawing_workspace.section.as_ref().and_then(|d| d.start), None, "far from every view");
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.0, 150.0), true);
        on_sheet(&mut h.app, &painter, at, &objects, sheet, Vec2::new(110.2, 150.0), true);
        assert_eq!(h.app.drawing_workspace.section.as_ref().and_then(|d| d.end), None, "a line of no length isn't ended");
        follow_sheet(&mut h.app, sheet + 1);
        assert_eq!(h.app.drawing_workspace.section.as_ref().map(|d| (d.start, d.sheet)), Some((None, Some(sheet + 1))));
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
            params(7, "full", &[a, b], "left"),
            json!({"parent": ids::encode(7), "line_mm": {"kind": "full", "points": [[0.0, 0.0], [10.0, 0.0]], "arrows": "left"}})
        );
    }
}
