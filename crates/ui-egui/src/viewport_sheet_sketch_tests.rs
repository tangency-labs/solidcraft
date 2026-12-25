use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, ids};

use super::*;
use crate::scenario::Harness;

/// Where the sketch lies: on the sheet, or on a view of the plate at a scale, turned by degrees.
#[derive(Clone, Copy, Debug)]
enum Place {
    Sheet,
    View(&'static str, f64),
}

const PLACES: [Place; 3] = [Place::Sheet, Place::View("1:1", 0.0), Place::View("1:2", 17.5)];

/// A plate drawn on a sheet, and an empty sketch open at `place`.
fn sketching(place: Place) -> Harness {
    sketching_after(place, |_| {})
}

/// The same, with `before` done to the empty design first.
fn sketching_after(place: Place, before: impl FnOnce(&mut Harness)) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    before(&mut h);
    // In millimetres whatever the design's units: a bare number is in those.
    h.app.run("solid.box", json!({"length": "40 mm", "width": "20 mm", "height": "3 mm"})).unwrap();
    crate::workspace::enter(&mut h.app, "drawing").unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    let owner = match place {
        Place::Sheet => json!(ids::encode(h.app.session.drawing("test").unwrap().sheets[0].id)),
        Place::View(scale, turn) => {
            let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": scale, "position_mm": [150, 150]})).unwrap();
            h.app.run("drawing.view.edit", json!({"view": made["view"], "set": {"rotation": turn}})).unwrap();
            made["view"].clone()
        }
    };
    h.frames(4);
    h.app.run("drawing.sketch.create", json!({"owner": owner})).unwrap();
    h.frames_after_preview(4);
    h
}

/// The ends of the open sketch's lines, in its own millimetres.
fn lines(h: &Harness) -> Vec<[[f64; 2]; 2]> {
    let solved = crate::sketch_view::tool_solved(&h.app).expect("a sketch is open");
    let sketch = &solved.sketch;
    let end = |point: usize| sketch.point(point).map_or([f64::NAN; 2], |p| [p.x, p.y]);
    sketch
        .curves
        .iter()
        .filter_map(|curve| match curve.kind {
            CurveKind::Line { a, b } => Some([end(a), end(b)]),
            _ => None,
        })
        .collect()
}

/// The dimensions of the open sketch: each one's id, its expression and what it holds, in mm.
fn sizes(h: &Harness) -> Vec<(String, String, f64)> {
    let solved = crate::sketch_view::tool_solved(&h.app).expect("a sketch is open");
    let size = |c: &solidcraft_engine::sketch::Constraint| (c.id.clone(), c.param.clone().unwrap_or_default(), c.kind.value().unwrap_or(f64::NAN));
    solved.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(size).collect()
}

fn close(got: [f64; 2], want: [f64; 2], within: f64) -> bool {
    (got[0] - want[0]).det_hypot(got[1] - want[1]) <= within
}

fn at(point: [f64; 2]) -> Value {
    json!({"sketch": point})
}

/// The Line tool draws between the points clicked, wherever the sketch lies and whatever its view's
/// scale and turn, as it does in a sketch of the model.
#[test]
fn a_line_clicked_on_a_sheet_joins_the_points_clicked() {
    for place in PLACES {
        let mut h = sketching(place);
        h.run(&json!([{"start": "sketch.line"}, {"click": at([10.0, 10.0])}, {"click": at([30.0, 25.0])}, {"key": "Escape"}, {"frames": 3}]))
            .unwrap();
        let drawn = lines(&h);
        assert_eq!(drawn.len(), 1, "{place:?}: {drawn:?}");
        assert!(close(drawn[0][0], [10.0, 10.0], 1e-9) && close(drawn[0][1], [30.0, 25.0], 1e-9), "{place:?}: {drawn:?}");
    }
}

/// A point dragged on a sheet ends where it is let go, as one step to undo.
#[test]
fn a_point_dragged_on_a_sheet_is_one_step_to_undo() {
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
        h.frames(3);
        let steps = h.app.session.undo.len();
        h.run(&json!([{"drag": [at([30.0, 25.0]), at([40.0, 10.0])] }, {"frames": 3}])).unwrap();
        let drawn = lines(&h);
        assert!(close(drawn[0][0], [10.0, 10.0], 1e-6) && close(drawn[0][1], [40.0, 10.0], 0.5), "{place:?}: {drawn:?}");
        assert_eq!(h.app.session.undo.len(), steps + 1, "{place:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        let back = lines(&h);
        assert!(close(back[0][1], [30.0, 25.0], 1e-9), "{place:?}: {back:?}");
    }
}

/// Presses the sketch's point `from` and moves to `to` in five frames, the button still down.
fn press_and_move(h: &mut Harness, from: [f64; 2], to: [f64; 2]) {
    let mut screen = |point: [f64; 2]| h.at(&at(point)).map(|[x, y]| pos2(x as f32, y as f32)).unwrap();
    let (a, b) = (screen(from), screen(to));
    let press = egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
    h.frame_with(vec![egui::Event::PointerMoved(a)]);
    h.frame_with(vec![press]);
    for step in 1..=5 {
        h.frame_with(vec![egui::Event::PointerMoved(a + (b - a) * (step as f32 / 5.0))]);
    }
}

fn release(h: &mut Harness, at_point: egui::Pos2) {
    let up = egui::Event::PointerButton { pos: at_point, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    h.frame_with(vec![up]);
    h.frames(3);
}

/// A drag on a sheet that can't be saved says why and is let go: the sheet shows the sketch as it is
/// saved, and there is nothing to undo.
#[test]
fn a_drag_on_a_sheet_that_cant_be_saved_goes_back() {
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
        h.frames(3);
        let (saved, steps) = (lines(&h), h.app.session.undo.len());
        press_and_move(&mut h, [30.0, 25.0], [40.0, 10.0]);
        assert!(h.app.session.sheet_sketch_drag().is_some(), "{place:?}: the drag is under way");
        crate::viewport::save_sketch_drag(&mut h.app, &json!({"cancel": "a value it can't read"}));
        assert!(h.app.session.sheet_sketch_drag().is_none(), "{place:?}: the drag is let go");
        assert!(h.app.status.is_some(), "{place:?}: the status line says why");
        assert_eq!((lines(&h), h.app.session.undo.len()), (saved, steps), "{place:?}");
    }
}

/// While a point is dragged on a sheet the design isn't touched and nothing is rebuilt: only the sketch
/// in hand is solved. Letting go saves the drag in one step, still without rebuilding the model.
#[test]
fn a_drag_on_a_sheet_rebuilds_nothing() {
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
        h.frames(3);
        let (doc, steps, built) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.evaluation_count());
        press_and_move(&mut h, [30.0, 25.0], [40.0, 12.0]);
        assert!(crate::viewport::sketch_dragging(&h.app), "{place:?}: the point is held");
        let live = h.app.session.sheet_sketch_drag().unwrap_or_else(|| panic!("{place:?}: no working copy")).clone();
        assert!(live.sketch.points.iter().any(|p| close([p.pos.x, p.pos.y], [40.0, 12.0], 1.0)), "{place:?}: the line follows the pointer");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "{place:?}: the design is saved to while dragging");
        assert_eq!((h.app.session.undo.len(), h.app.session.evaluation_count()), (steps, built), "{place:?}");
        let [x, y] = h.at(&at([40.0, 12.0])).unwrap();
        release(&mut h, pos2(x as f32, y as f32));
        assert!(!crate::viewport::sketch_dragging(&h.app) && h.app.session.sheet_sketch_drag().is_none(), "{place:?}");
        assert!(close(lines(&h)[0][1], [40.0, 12.0], 1.0), "{place:?}: {:?}", lines(&h));
        assert_eq!((h.app.session.undo.len(), h.app.session.evaluation_count()), (steps + 1, built), "{place:?}");
    }
}

/// A sketch closed under a drag, by a script or an agent, ends the drag at the button's release. The
/// next sketch opens with nothing held, and the model has no new step.
#[test]
fn a_sketch_closed_under_a_drag_lets_go_of_it() {
    for close_with in ["sketch.finish", "sketch.cancel"] {
        let mut h = sketching(Place::Sheet);
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
        h.frames(3);
        let features = h.app.session.doc.features.len();
        press_and_move(&mut h, [30.0, 25.0], [40.0, 12.0]);
        assert!(crate::viewport::sketch_dragging(&h.app), "{close_with}: the point is held");
        h.app.run(close_with, json!({})).unwrap();
        h.frames(2);
        release(&mut h, pos2(400.0, 300.0));
        assert!(!crate::viewport::sketch_dragging(&h.app), "{close_with}: the drag is over");
        assert!(h.app.session.sheet_sketch_drag().is_none() && h.app.session.active_sheet_sketch.is_none(), "{close_with}");
        assert_eq!(h.app.session.doc.features.len(), features, "{close_with}");
    }
}

/// Undo under the held button takes the drag back and ends it: moving on moves nothing, draws no
/// selection box, and letting go saves nothing. A second Undo takes the step before, and Redo brings it
/// back, with nothing of the drag in either.
#[test]
fn undo_under_a_held_drag_on_a_sheet_ends_it() {
    let undo = json!({"key": "Z", "cmd": true});
    for (keys, there, undone) in [(vec![undo.clone()], true, 0), (vec![undo.clone(), undo.clone()], false, 1)] {
        let mut h = sketching(Place::Sheet);
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
        h.frames(3);
        let steps = h.app.session.undo.len();
        press_and_move(&mut h, [30.0, 25.0], [40.0, 12.0]);
        assert!(crate::viewport::sketch_dragging(&h.app), "the point is held");
        for key in &keys {
            h.step(key).unwrap();
            h.frames(1);
        }
        let is = |h: &Harness, when: &str| {
            assert!(!crate::viewport::sketch_dragging(&h.app) && h.app.viewport.boxsel.is_none(), "{when}: the drag is over");
            assert!(h.app.session.sheet_sketch_drag().is_none(), "{when}");
            let drawn = lines(h);
            assert_eq!(drawn.len(), usize::from(there), "{when}: {drawn:?}");
            assert!(drawn.iter().all(|line| close(line[1], [30.0, 25.0], 1e-9)), "{when}: {drawn:?}");
            assert_eq!(h.app.session.undo.len(), steps - undone, "{when}");
        };
        is(&h, "undone");
        let corner = h.at(&at([10.0, 10.0])).map(|[x, y]| pos2(x as f32, y as f32)).unwrap();
        for step in 1..=5 {
            h.frame_with(vec![egui::Event::PointerMoved(corner + egui::vec2(20.0, 8.0) * step as f32)]);
        }
        is(&h, "moved on");
        release(&mut h, corner + egui::vec2(100.0, 40.0));
        is(&h, "let go");
        if undone == 1 {
            h.app.run("edit.redo", json!({})).unwrap();
            assert!(close(lines(&h)[0][1], [30.0, 25.0], 1e-9), "Redo brings the line back as drawn: {:?}", lines(&h));
        }
    }
}

/// With a Model view beside the sheet, whichever of the two is drawn first, a drag on the sheet's
/// sketch ends where it is let go, on the snap found there, and a selection box picks what it holds.
#[test]
fn a_model_view_beside_a_sheet_ends_neither_its_drag_nor_its_box() {
    use solidcraft_views::{Edge, ViewKind};
    for edge in [Edge::Left, Edge::Right] {
        let mut h = sketching(Place::Sheet);
        let model = h.app.docs.views.views().iter().find(|view| view.kind == ViewKind::Model).unwrap().id;
        assert_eq!(crate::documents::view_beside(&mut h.app, Some(model), edge), Some(model));
        h.frames_after_preview(4);
        assert!(crate::view_tiles::shown(&h.app), "{edge:?}: both views are shown");
        h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]], "ids": ["low"]})).unwrap();
        h.app.run("sketch.line", json!({"points": [[60, 10], [60, 40]], "ids": ["target"]})).unwrap();
        h.frames(3);
        let points = |h: &Harness| crate::sketch_view::tool_solved(&h.app).unwrap().sketch.points.len();
        let (steps, before) = (h.app.session.undo.len(), points(&h));
        press_and_move(&mut h, [30.0, 25.0], [60.0, 40.0]);
        let [x, y] = h.at(&at([60.0, 40.0])).unwrap();
        release(&mut h, pos2(x as f32, y as f32));
        assert!(close(lines(&h)[0][1], [60.0, 40.0], 1e-6), "{edge:?}: {:?}", lines(&h));
        assert_eq!(points(&h), before - 1, "{edge:?}: let go on another line's end, the two are one point");
        assert_eq!(h.app.session.undo.len(), steps + 1, "{edge:?}");

        h.app.session.selection.clear();
        press_and_move(&mut h, [5.0, 50.0], [70.0, 2.0]);
        let [x, y] = h.at(&at([70.0, 2.0])).unwrap();
        release(&mut h, pos2(x as f32, y as f32));
        assert!(!h.app.session.selection.is_empty(), "{edge:?}: the box picks the lines it holds");
        assert!(h.app.viewport.boxsel.is_none(), "{edge:?}");
    }
}

/// A line drawn with the mouse is where the printed one is, to a hundredth of a millimetre, however
/// near the sheet is seen.
#[test]
fn a_line_is_drawn_where_it_prints_at_every_zoom() {
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.line", json!({"points": [[5, 2], [35, 20]], "infer": false})).unwrap();
        h.frames(3);
        for zoom in [0.25, 1.0, 4.0] {
            crate::drawing_sheet_page::set_navigation_zoom(&mut h.app, zoom);
            h.frames(3);
            let percent = crate::drawing_sheet_page::navigation_percent(&h.app);
            assert!((f64::from(percent) - zoom * 100.0).abs() < 0.5, "{place:?}: seen at {percent} %, not {zoom}");
            let mut on_paper = |point: [f64; 2]| {
                let [x, y] = h.at(&at(point)).unwrap();
                let (sheet, p) = crate::drawing_sheet_page::paper_under(&h.app, pos2(x as f32, y as f32)).unwrap();
                (sheet, [p.x, p.y])
            };
            let ((sheet, a), (_, b)) = (on_paper([5.0, 2.0]), on_paper([35.0, 20.0]));
            let shown = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap();
            let printed = shown.scene.groups.iter().flat_map(|group| &group.items).any(|item| match item {
                solidcraft_engine::geom::paper::Item::Stroke { path, .. } => match path.as_slice() {
                    [segment] => {
                        let (from, to) = (segment.start(), segment.end());
                        let is = |one: [f64; 2], other: [f64; 2]| close([from.x, from.y], one, 0.01) && close([to.x, to.y], other, 0.01);
                        is(a, b) || is(b, a)
                    }
                    _ => false,
                },
                _ => false,
            });
            assert!(printed, "{place:?} at {zoom}: no printed line from {a:?} to {b:?}");
        }
    }
}

/// A view's sketch is seen where it prints: half size and turned with its view.
#[test]
fn a_views_sketch_is_seen_at_its_views_scale_and_turn() {
    let (sin, cos) = 17.5_f64.to_radians().det_sin_cos();
    let mut h = sketching(Place::View("1:2", 17.5));
    let mut paper = |point: [f64; 2]| {
        let [x, y] = h.at(&at(point)).unwrap();
        crate::drawing_sheet_page::paper_under(&h.app, pos2(x as f32, y as f32)).unwrap().1
    };
    let (origin, along, up) = (paper([0.0, 0.0]), paper([40.0, 0.0]), paper([0.0, 40.0]));
    assert!(close([along.x - origin.x, along.y - origin.y], [20.0 * cos, 20.0 * sin], 0.01), "{origin:?} {along:?}");
    assert!(close([up.x - origin.x, up.y - origin.y], [-20.0 * sin, 20.0 * cos], 0.01), "{origin:?} {up:?}");
}

/// In a view's sketch the Line tool takes the ends and middles of the edges the view draws, which
/// links the edge in the line's own step, and Project takes an edge clicked. The plate's front view
/// draws it 40 wide and 3 high. A sheet's own sketch has no edges, so Project is greyed there.
#[test]
fn a_views_sketch_takes_the_edges_its_view_draws() {
    let linked = |h: &Harness| {
        let solved = crate::sketch_view::tool_solved(&h.app).expect("a sketch is open");
        solved.sketch.links.len()
    };
    for place in [Place::View("1:1", 0.0), Place::View("1:2", 17.5)] {
        let mut h = sketching(place);
        let steps = h.app.session.undo.len();
        h.run(&json!([
            {"start": "sketch.line"}, {"move": at([39.0, 2.9])}, {"frames": 2}, {"click": at([39.0, 2.9])},
            {"click": at([60.0, 40.0])}, {"key": "Escape"}, {"frames": 3}
        ]))
        .unwrap();
        assert_eq!((linked(&h), h.app.session.undo.len()), (1, steps + 1), "{place:?}: linked in the line's own step");
        let drawn = lines(&h);
        assert!(drawn.iter().any(|line| close(line[0], [40.0, 3.0], 1e-6) && line[1][1] > 30.0), "{place:?}: from the corner: {drawn:?}");

        h.run(&json!([{"key": "Escape"}, {"start": "sketch.project"}, {"move": at([10.0, 0.0])}, {"frames": 2}])).unwrap();
        assert!(crate::drawing_workspace::sheet_sketch::snap_edge(&h.app).is_some(), "{place:?}: the edge is lit before the click");
        h.run(&json!([{"click": at([10.0, 0.0])}, {"key": "Escape"}, {"frames": 3}])).unwrap();
        assert_eq!(linked(&h), 2, "{place:?}");
        let bottom = lines(&h).iter().any(|line| line.iter().all(|end| end[1].abs() < 1e-6));
        assert!(bottom, "{place:?}: the bottom edge is projected: {:?}", lines(&h));
    }
    let mut h = sketching(Place::Sheet);
    let why = h.app.run("sketch.project", json!({"refs": ["origin"]})).unwrap_err();
    assert!(why.contains("sketch on a view"), "{why}");
}

/// A right click on an edge projected into a view's sketch offers Break Link, which works, and none of the
/// commands that manage a model sketch's projection, which would act on the model.
#[test]
fn a_projected_edges_menu_on_a_view_offers_only_what_works_there() {
    let mut h = sketching(Place::View("1:1", 0.0));
    h.run(
        &json!([{"start": "sketch.project"}, {"move": at([10.0, 0.0])}, {"frames": 2}, {"click": at([10.0, 0.0])}, {"key": "Escape"}, {"frames": 3}]),
    )
    .unwrap();
    h.step(&json!({"click": at([12.0, 0.0]), "button": "right"})).unwrap();
    assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchCurve { .. }]), "{:?}", h.app.session.selection);
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let managed =
        ["sketch.update_references", "sketch.freeze_link", "sketch.resume_link", "ui.repairLink", "sketch.link_visibility", "sketch.remove_link"];
    assert!(!menu.iter().any(|item| managed.contains(&item.id.as_str())), "{:?}", menu.iter().map(|item| item.id.as_str()).collect::<Vec<_>>());
    assert!(menu.iter().any(|item| item.id == "sketch.break_link" && item.enabled));
    h.step(&json!({"click": {"handle": "menu:sketch.break_link"}})).unwrap();
    h.frames(2);
    let solved = crate::sketch_view::tool_solved(&h.app).expect("the sketch stays open");
    assert!(solved.sketch.links.is_empty() && !solved.sketch.curves.is_empty(), "the line stays, on its own");
}

/// With a sheet's sketch open, a click and a box drag pick only from it: not the views and marks of
/// the sheet, and never the model's sketch.
#[test]
fn a_sheet_sketch_leaves_the_sheet_and_the_model_alone() {
    let mut h = sketching(Place::View("1:1", 0.0));
    h.app.run("sketch.line", json!({"points": [[10, 10], [30, 25]]})).unwrap();
    h.frames(3);
    let model = |h: &Harness| h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).count();
    let (features, sketches) = (h.app.session.doc.features.len(), model(&h));
    // Beside the line's middle, which is a pick of its own.
    h.run(&json!([{"click": at([14.0, 13.0])}, {"frames": 2}])).unwrap();
    assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchCurve { sketch: None, .. }]), "{:?}", h.app.session.selection);
    // Over the plate's own outline, away from the line.
    h.run(&json!([{"click": at([0.0, 0.0])}, {"frames": 2}])).unwrap();
    assert!(!h.app.session.selection.iter().any(|sel| matches!(sel, Sel::Drawing { .. })), "{:?}", h.app.session.selection);
    h.run(&json!([{"drag": [at([5.0, 5.0]), at([35.0, 30.0])]}, {"frames": 2}])).unwrap();
    assert!(h.app.session.selection.iter().any(|sel| matches!(sel, Sel::SketchCurve { .. })), "{:?}", h.app.session.selection);
    assert!(!h.app.session.selection.iter().any(|sel| matches!(sel, Sel::Drawing { .. })));
    assert_eq!((h.app.session.doc.features.len(), model(&h)), (features, sketches));
    assert!(h.app.session.active_sketch.is_none());
}

/// With a sheet's sketch open, a key that a sketch tool shares with a model tool is the sketch tool's,
/// "Keep model keys out of sketches" keeps the model's out, and the ring round the pointer is the
/// sketch's. Finished, they are the model's again.
#[test]
fn keys_and_the_ring_are_the_sketchs_on_a_sheet() {
    let mut h = sketching(Place::Sheet);
    let key = |h: &Harness, key: &str| crate::keymap::command_for(&h.app, key);
    let finish = |h: &Harness| crate::context_menu::radial_items(&h.app).iter().any(|item| item.id == "ui.finishSketch" && item.enabled);
    assert_eq!(key(&h, "M"), Some("sketch.move"));
    assert!(finish(&h), "Finish Sketch is in the ring");
    h.app.preferences.sketch_keys_only = true;
    assert_eq!((key(&h, "L"), key(&h, "E")), (Some("sketch.line"), None));
    h.app.preferences.sketch_keys_only = false;
    h.app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(key(&h, "M"), Some("solid.move"));
    assert!(!finish(&h));
}

/// A sketch tool starts by its key on a sheet, D the sketch's own Dimension and not the drawing's, and a
/// model command's key does nothing to the model behind it.
#[test]
fn a_sketch_tools_key_starts_it_on_a_sheet() {
    let mut h = sketching(Place::Sheet);
    for (key, tool) in [("L", "sketch.line"), ("D", "sketch.dimension")] {
        h.run(&json!([{"key": key}, {"frames": 2}])).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some(tool), "{key}");
        assert!(!crate::drawing_workspace::placing_dimension(&h.app), "{key}");
        h.run(&json!([{"key": "Escape"}, {"frames": 40}])).unwrap();
        assert!(h.app.tool.is_none(), "{key}: Esc puts the tool down");
    }
    let model = h.app.session.doc.features.len();
    h.run(&json!([{"key": "E"}, {"frames": 2}])).unwrap();
    assert!(h.app.tool.is_none() && h.app.dialog.is_none() && h.app.session.doc.features.len() == model);
    assert!(h.app.session.active_sheet_sketch.is_some(), "the sketch stays open");
}

/// Every tool of the Sketch tab does something on a sheet, or is greyed with the reason.
#[test]
fn every_sketch_tool_works_on_a_sheet_or_says_why_not() {
    let mut silent = Vec::new();
    for spec in solidcraft_engine_app::command_specs().into_iter().filter(|spec| spec.tab == "SKETCH") {
        let mut h = sketching(Place::Sheet);
        let info = spec.info(&h.app.session);
        if !info.enabled {
            if info.disabled_reason.as_deref().unwrap_or_default().trim().is_empty() {
                silent.push(format!("{}: grey without a reason", spec.id));
            }
            continue;
        }
        // A file dialog that stays open, as a person's does.
        h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
        let before = h.app.session.doc.clone();
        h.app.status = None;
        h.app.start(spec.id);
        h.frames(2);
        let asks = h.app.file_picker_busy() || h.app.sketch_report.is_some();
        let opened = asks || h.app.tool.is_some() || h.app.dialog.is_some() || h.app.session.active_sheet_sketch.is_none();
        let answered = h.app.status.is_some() || !std::sync::Arc::ptr_eq(&before, &h.app.session.doc);
        if !opened && !answered {
            silent.push(format!("{}: nothing happened", spec.id));
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

/// A dimension is placed with the value typed, opens again on a double-click and takes another one,
/// in the design's units, each time as one step to undo. The model gets no parameter from it.
#[test]
fn a_sheet_dimension_is_typed_and_typed_again() {
    for place in PLACES {
        for (units, first, second) in [("mm", ("25", "25", 25.0), ("32", "32", 32.0)), ("in", ("1", "1 in", 25.4), ("1.5", "1.5 in", 38.1))] {
            let mut h = sketching_after(place, |h| h.app.session.doc_mut().units = units.into());
            h.app.run("sketch.line", json!({"points": [[10, 10], [70, 10]]})).unwrap();
            h.frames(3);
            let params = h.app.session.doc.params.clone();
            let steps = h.app.session.undo.len();
            // Clear of the line's ends and middle, which are picks of their own, at half scale too.
            h.run(&json!([{"start": "sketch.dimension"}, {"click": at([25.0, 10.0])}, {"frames": 2}])).unwrap();
            assert!(crate::dim_view::editing(), "{place:?} {units}: {:?}", h.app.status);
            h.run(&json!([{"text": first.0}, {"key": "Enter"}, {"key": "Escape"}, {"frames": 3}])).unwrap();
            let is = |h: &Harness, want: (&str, &str, f64)| {
                let sizes = sizes(h);
                let [(_, expr, mm)] = sizes.as_slice() else { panic!("{place:?} {units}: {sizes:?}") };
                assert!(expr == want.1 && (mm - want.2).abs() < 1e-6, "{place:?} {units}: {sizes:?}");
                let [[a, b]] = lines(h)[..] else { panic!("{:?}", lines(h)) };
                assert!((close(a, b, want.2 + 1e-5)) && !close(a, b, want.2 - 1e-5), "{place:?} {units}: {a:?} {b:?}");
            };
            is(&h, first);
            assert_eq!(h.app.session.undo.len(), steps + 1, "{place:?} {units}");

            let id = sizes(&h)[0].0.clone();
            h.frames(40);
            h.run(&json!([{"click": {"dimension": id}, "double": true}, {"frames": 2}])).unwrap();
            assert!(crate::dim_view::editing(), "{place:?} {units}: {:?}", h.app.status);
            h.run(&json!([{"text": second.0}, {"key": "Enter"}, {"frames": 3}])).unwrap();
            assert!(!crate::dim_view::editing(), "{place:?} {units}: {:?}", h.app.status);
            is(&h, second);
            assert_eq!(h.app.session.undo.len(), steps + 2, "{place:?} {units}");
            h.app.run("edit.undo", json!({})).unwrap();
            is(&h, first);
            assert_eq!(h.app.session.doc.params, params);
            crate::dim_view::cancel();
        }
    }
}

/// `name = value` typed for a sheet's dimension defines no parameter: it is refused in the app's own words.
#[test]
fn a_sheet_dimension_that_would_define_a_parameter_says_why_not() {
    let mut h = sketching(Place::Sheet);
    h.app.run("sketch.line", json!({"points": [[10, 10], [40, 10]]})).unwrap();
    let line = h.app.session.drawing("test").unwrap().sketches[0].sketch.curves[0].id.clone();
    let sized = |h: &mut Harness, value: &str| h.app.run("sketch.dimension", json!({"entities": [line], "value": value}));
    let why = sized(&mut h, "Width = 30").unwrap_err();
    assert!(crate::friendly_error("sketch.dimension", &why).ends_with(tr!("sketch.error.paper_definition")), "{why}");
    sized(&mut h, "30").unwrap();
    let id = sizes(&h)[0].0.clone();
    let why = h.app.run("sketch.dimension_value", json!({"dimension": id, "value": "Width = 25"})).unwrap_err();
    assert!(crate::friendly_error("sketch.dimension_value", &why).ends_with(tr!("sketch.error.paper_definition")), "{why}");
}

/// The Sheet Sketch button's sketch goes when it is finished with nothing drawn in it, and stays with a
/// line in it.
#[test]
fn a_blank_sheet_sketch_goes_when_it_is_finished() {
    for drawn in [false, true] {
        let mut h = sketching(Place::Sheet);
        h.app.finish_sketch();
        let before = h.app.session.drawing("test").unwrap().sketches.len();
        crate::sketch_view::start_sheet(&mut h.app).unwrap();
        h.frames(3);
        assert!(h.app.session.active_sheet_sketch.is_some());
        if drawn {
            h.app.run("sketch.line", json!({"points": [[10, 10], [40, 10]]})).unwrap();
        }
        h.app.finish_sketch();
        h.frames(3);
        assert!(h.app.session.active_sheet_sketch.is_none());
        assert_eq!(h.app.session.drawing("test").unwrap().sketches.len(), before + usize::from(drawn), "a line drawn: {drawn}");
    }
}

/// Two dimensions may hold the same text: changing one leaves the other. The same value again, and a
/// value that can't be used, change nothing.
#[test]
fn changing_one_sheet_dimension_leaves_its_twin() {
    let mut h = sketching(Place::Sheet);
    for (id, y) in [("low", 10), ("high", 60)] {
        h.app.run("sketch.line", json!({"points": [[10, y], [40, y]], "ids": [id], "connect": false, "infer": false})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": [id], "value": 25})).unwrap();
    }
    h.frames(3);
    let id = sizes(&h)[0].0.clone();
    let held = |h: &Harness| sizes(h).into_iter().map(|(_, expr, _)| expr).collect::<Vec<_>>();
    for (typed, open, want) in [("25", false, ["25", "25"]), ("nosuch * 2", true, ["25", "25"]), ("31", false, ["31", "25"])] {
        let steps = h.app.session.undo.len();
        h.frames(40);
        h.run(&json!([{"click": {"dimension": id}, "double": true}, {"frames": 2}, {"text": typed}, {"key": "Enter"}, {"frames": 3}])).unwrap();
        assert_eq!(crate::dim_view::editing(), open, "{typed}: {:?}", h.app.status);
        assert_eq!(held(&h), want, "{typed}");
        assert_eq!(h.app.session.undo.len(), steps + usize::from(typed == "31"), "{typed}");
        crate::dim_view::cancel();
    }
}

/// Esc twice finishes the sheet's sketch. A blank sketch of the model that has the same number stays.
#[test]
fn escape_twice_never_deletes_a_model_sketch_with_the_same_number() {
    let mut h = sketching_after(Place::Sheet, |h| {
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    });
    h.app.preferences.escape_twice_finishes_sketch = true;
    let number = crate::sketch_view::tool_sketch(&h.app).expect("a sketch is open").id();
    // Numbers are drawn at random: the model's sketch is given the sheet sketch's.
    let model = h.app.session.doc_mut().features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).unwrap();
    model.id = number;
    assert!(h.app.session.doc.sketch(number).is_ok());
    let features = h.app.session.doc.features.len();
    h.run(&json!([{"key": "Escape"}, {"key": "Escape"}, {"frames": 3}])).unwrap();
    assert!(h.app.session.active_sheet_sketch.is_none(), "Esc twice finishes the sketch");
    assert_eq!(h.app.session.doc.features.len(), features);
}

/// A finished sketch is picked by its line on the sheet, and a double-click, the menu's Edit Sketch and
/// its Browser row each open it again; the menu's Delete takes it away and Undo brings it back.
#[test]
fn a_finished_sketch_is_picked_on_the_sheet_and_opened_again() {
    use solidcraft_engine::{Sel, geom::paper::Item};
    for place in PLACES {
        let mut h = sketching(place);
        h.app.ui.show_browser = true;
        // Below the plate: a turned view's label stands above it, and its words are picked before a line.
        h.app.run("sketch.line", json!({"points": [[10, -30], [30, -15]]})).unwrap();
        let sketch = h.app.session.active_sheet_sketch.as_ref().expect("a sketch is open").sketch;
        let finish = |h: &mut Harness| {
            h.app.run("sketch.finish", json!({})).unwrap();
            h.frames_after_preview(4);
        };
        finish(&mut h);
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        // The middle of the line, on the screen the sheet is shown on now.
        let line = |h: &mut Harness| {
            let shown = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap();
            let group = shown.scene.groups.iter().find(|group| group.object == sketch).expect("the sketch is drawn");
            let Item::Stroke { path, .. } = &group.items[0] else { panic!("not a line: {:?}", group.items[0]) };
            let (at, size) = ((path[0].start() + path[0].end()) * 0.5, shown.scene.size_mm);
            let paper = crate::scenario::rect_of("sheet:paper").unwrap();
            [paper.left() + paper.width() * (at.x / size.x) as f32, paper.bottom() - paper.height() * (at.y / size.y) as f32]
        };
        let picked = |h: &Harness| -> Vec<u64> {
            h.app.session.selection.iter().filter_map(|s| if let Sel::Drawing { object, .. } = s { Some(*object) } else { None }).collect()
        };
        let editing = |h: &Harness| h.app.session.active_sheet_sketch.as_ref().map(|open| open.sketch);
        let steps = h.app.session.undo.len();

        let at = line(&mut h);
        h.run(&json!([{"click": at}, {"frames": 3}])).unwrap();
        assert_eq!((picked(&h), editing(&h)), (vec![sketch], None), "{place:?}: a click only picks it: {:?}", h.app.session.selection);
        h.run(&json!([{"click": at, "double": true}, {"frames": 4}])).unwrap();
        assert_eq!(editing(&h), Some(sketch), "{place:?}: a double-click opens it");
        finish(&mut h);

        let at = line(&mut h);
        h.run(&json!([{"click": at, "button": "right"}, {"frames": 3}])).unwrap();
        let menu = crate::context_menu::describe(&h.app);
        let rows: Vec<&str> = menu["items"].as_array().unwrap().iter().filter_map(|item| item["label"].as_str()).collect();
        assert_eq!(&rows[..2], ["Edit Sketch", "Delete"], "{place:?}: {rows:?}");
        crate::context_menu::pick(&mut h.app, "Edit Sketch").unwrap();
        h.frames(4);
        assert_eq!(editing(&h), Some(sketch), "{place:?}: the menu's Edit Sketch opens it");
        finish(&mut h);

        let row = format!("drawing:browser:sheet:{}:sketch:{}", ids::encode(sheet), ids::encode(sketch));
        h.run(&json!([{"click": {"handle": row}, "double": true}, {"frames": 4}])).unwrap();
        assert_eq!(editing(&h), Some(sketch), "{place:?}: its Browser row opens it");
        finish(&mut h);
        assert_eq!(h.app.session.undo.len(), steps, "{place:?}: looking changes nothing");

        h.run(&json!([{"click": {"handle": row}, "button": "right"}, {"frames": 3}])).unwrap();
        crate::context_menu::pick(&mut h.app, "Delete").unwrap();
        h.frames(4);
        assert!(h.app.session.drawing("test").unwrap().sheet_sketch(sketch).is_none(), "{place:?}: Delete");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.drawing("test").unwrap().sheet_sketch(sketch).is_some(), "{place:?}: Undo");
    }
}

/// The fills of the drawing open, as `(id, sketch, paint)`.
fn fills(h: &Harness) -> Vec<(u64, u64, solidcraft_engine::doc::drawing::FillPaint)> {
    h.app.session.drawing("test").unwrap().fills.iter().map(|fill| (fill.id, fill.sketch, fill.paint.clone())).collect()
}

/// The screen point where the open sketch's `(x, y)` lies on the sheet, for use once it is finished.
fn on_page(h: &mut Harness, x: f64, y: f64) -> [f32; 2] {
    let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
    let shown = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap();
    let place = shown.sketches[0].place;
    let at = place.map_or(Vec2::new(x, y), |place| place.apply(Vec2::new(x, y)));
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let size = shown.scene.size_mm;
    [paper.left() + paper.width() * (at.x / size.x) as f32, paper.bottom() - paper.height() * (at.y / size.y) as f32]
}

/// The Hatch button fills the closed shape clicked, on the sheet's sketch or a view's: one undo step a
/// click, a double-click one fill. The hole in the shape is a shape of its own. A shape filled already
/// takes the card's paint instead of a second fill. Beside every shape, a click makes nothing and says
/// why. Finish puts the tool away.
#[test]
fn the_hatch_button_fills_the_closed_shape_clicked() {
    use solidcraft_engine::doc::drawing::FillPaint;
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [20, 10], "radius": 6})).unwrap();
        let sketch = h.app.session.active_sheet_sketch.as_ref().unwrap().sketch;
        // The button finishes the open sketch first.
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"), "{place:?}");
        h.frames_after_preview(4);
        assert!(h.app.session.active_sheet_sketch.is_none() && crate::drawing_workspace::placing_fill(&h.app), "{place:?}");
        let (ring, hole, beside) = (on_page(&mut h, 4.0, 4.0), on_page(&mut h, 20.0, 10.0), on_page(&mut h, 60.0, 50.0));
        let steps = h.app.session.undo.len();

        h.run(&json!([{"move": ring}, {"frames": 3}])).unwrap();
        assert!(fills(&h).is_empty(), "{place:?}: pointing makes nothing");
        h.run(&json!([{"click": ring}, {"frames": 60}])).unwrap();
        let made = fills(&h);
        assert_eq!((made.len(), made[0].1, h.app.session.undo.len()), (1, sketch, steps + 1), "{place:?}");
        assert!(matches!(made[0].2, FillPaint::Hatch { pen_width_mm, .. } if pen_width_mm == 0.25), "{place:?}: {:?}", made[0].2);
        h.run(&json!([{"click": hole, "double": true}, {"frames": 60}])).unwrap();
        assert_eq!((fills(&h).len(), h.app.session.undo.len()), (2, steps + 2), "{place:?}: the hole, once for a double-click");

        h.run(&json!([{"click": beside}, {"frames": 60}])).unwrap();
        assert_eq!((fills(&h).len(), h.app.session.undo.len()), (2, steps + 2), "{place:?}: nothing beside the shapes");
        let said = h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
        assert_eq!(said, tr!("ui.drawing_fill_tool.no_shape"), "{place:?}");

        h.app.run("drawing.fill.edit", json!({"fill": ids::encode(made[0].0), "paint": {"kind": "solid"}})).unwrap();
        h.frames_after_preview(4);
        h.run(&json!([{"click": ring}, {"frames": 60}])).unwrap();
        let paint = h.app.session.drawing("test").unwrap().sheet_fill(made[0].0).unwrap().paint.clone();
        assert_eq!((fills(&h).len(), &paint), (2, &made[0].2), "{place:?}: a filled shape takes the card's paint");

        let finish = h.widget("Finish").expect("the card's Finish");
        h.run(&json!([{"click": finish}, {"frames": 3}])).unwrap();
        assert!(!crate::drawing_workspace::placing_fill(&h.app), "{place:?}");
        for _ in 0..4 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert!(fills(&h).is_empty(), "{place:?}: one undo a click");
    }
}

/// A placed fill is picked where it is painted. Its card changes its paint in one undo step, and an
/// untouched OK changes nothing. The card follows an undo. Its right-click menu and its Browser row
/// edit and delete it, and Delete leaves its sketch.
#[test]
fn a_placed_fill_is_picked_edited_and_deleted() {
    use solidcraft_engine::{Sel, doc::drawing::FillPaint};
    for place in PLACES {
        let mut h = sketching(place);
        h.app.ui.show_browser = true;
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
        let sketch = h.app.session.active_sheet_sketch.as_ref().unwrap().sketch;
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"));
        h.frames_after_preview(4);
        let at = on_page(&mut h, 11.0, 7.0);
        h.run(&json!([{"click": at}, {"frames": 60}, {"key": "Escape"}, {"frames": 60}])).unwrap();
        let [(fill, _, _)] = fills(&h)[..] else { panic!("{place:?}: not one fill") };
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        h.frames_after_preview(4);
        let steps = h.app.session.undo.len();

        h.run(&json!([{"click": at}, {"frames": 60}])).unwrap();
        assert!(
            matches!(h.app.session.selection.as_slice(), [Sel::Drawing { object, .. }] if *object == fill),
            "{place:?}: {:?}",
            h.app.session.selection
        );
        let ok = |h: &mut Harness| {
            h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
            h.frames_after_preview(4);
        };
        ok(&mut h);
        assert_eq!(h.app.session.undo.len(), steps, "{place:?}: an untouched OK changes nothing");

        let edit = |h: &mut Harness| {
            h.run(&json!([{"click": at, "button": "right"}, {"frames": 3}])).unwrap();
            let menu = crate::context_menu::describe(&h.app);
            let rows: Vec<&str> = menu["items"].as_array().unwrap().iter().filter_map(|item| item["label"].as_str()).collect();
            assert_eq!(&rows[..2], ["Edit Fill", "Delete"], "{place:?}: {rows:?}");
            crate::context_menu::pick(&mut h.app, "Edit Fill").unwrap();
            h.frames(4);
        };
        let pen = |h: &Harness| match &fills(h)[0].2 {
            FillPaint::Hatch { pen_width_mm, .. } => Some(*pen_width_mm),
            FillPaint::Solid => None,
        };
        edit(&mut h);
        let field = crate::scenario::rect_of("drawing:fill:pen").expect("a hatch has a line width").center();
        h.step(&json!({"click": [field.x, field.y], "double": true})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "0,5"})).unwrap();
        ok(&mut h);
        assert_eq!((pen(&h), h.app.session.undo.len()), (Some(0.5), steps + 1), "{place:?}");
        edit(&mut h);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames_after_preview(4);
        ok(&mut h);
        assert_eq!((pen(&h), h.app.session.undo.len()), (Some(0.25), steps), "{place:?}: the card follows an undo");

        let row = format!("drawing:browser:sheet:{}:fill:{}", ids::encode(sheet), ids::encode(fill));
        h.run(&json!([{"click": {"handle": row}, "button": "right"}, {"frames": 3}])).unwrap();
        crate::context_menu::pick(&mut h.app, "Delete").unwrap();
        h.frames(4);
        assert!(fills(&h).is_empty() && h.app.session.drawing("test").unwrap().sheet_sketch(sketch).is_some(), "{place:?}: Delete");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(fills(&h).len(), 1, "{place:?}: Undo");
    }
}

/// Pick another shape on a fill's card gives the fill the closed shape clicked next, of its own sketch, in
/// one undo step and with its paint kept. Esc, a right-click and the button again keep the shape and the
/// card. A shape another fill has is refused. A fill that lost its shape is mended the same way.
#[test]
fn a_fill_takes_another_shape_of_its_sketch() {
    for place in PLACES {
        let mut h = sketching(place);
        for x in [0, 30, 60] {
            h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 20]})).unwrap();
        }
        let sketch = h.app.session.active_sheet_sketch.as_ref().unwrap().sketch;
        assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"));
        h.frames_after_preview(4);
        let [first, second, third] = [11.0, 41.0, 71.0].map(|x| on_page(&mut h, x, 7.0));
        let beside = on_page(&mut h, 25.0, 7.0);
        h.run(&json!([{"click": first}, {"frames": 60}])).unwrap();
        let one = fills(&h)[0].0;
        h.run(&json!([{"click": third}, {"frames": 60}, {"key": "Escape"}, {"frames": 60}])).unwrap();
        let was = fills(&h);
        assert_eq!(was.len(), 2, "{place:?}");
        let two = was.iter().find(|fill| fill.0 != one).unwrap().0;
        // As they were made: the drawing keeps them in the order of their random ids.
        let shapes = |h: &Harness| [one, two].map(|id| h.app.session.drawing("test").unwrap().sheet_fill(id).unwrap().boundary.clone());
        let before = shapes(&h);
        let steps = h.app.session.undo.len();
        let button = tr!("ui.drawing_fill_tool.change_shape");
        let press = |h: &mut Harness| {
            h.step(&json!({"widget": button})).unwrap();
            h.frames(3);
        };
        let picking = |h: &Harness| crate::drawing_workspace::placing_fill(&h.app);

        h.run(&json!([{"click": first}, {"frames": 60}])).unwrap();
        for keeps in [json!([{"key": "Escape"}, {"frames": 3}]), json!([{"click": second, "button": "right"}, {"frames": 3}])] {
            press(&mut h);
            assert!(picking(&h) && h.widget(tr!("ui.drawing_fill_tool.pick_shape")).is_some(), "{place:?}");
            h.run(&keeps).unwrap();
            assert!(!picking(&h) && h.widget(button).is_some(), "{place:?}: {keeps}: the card stays");
        }
        press(&mut h);
        press(&mut h);
        assert!(!picking(&h), "{place:?}: the button again keeps the shape");
        press(&mut h);
        for (at, why) in [(beside, tr!("ui.drawing_fill_tool.no_shape")), (third, tr!("ui.drawing_fill_tool.taken"))] {
            h.run(&json!([{"click": at}, {"frames": 60}])).unwrap();
            let said = h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
            assert_eq!((said.as_str(), picking(&h)), (why, true), "{place:?}");
        }
        assert_eq!((shapes(&h), h.app.session.undo.len()), (before.clone(), steps), "{place:?}: nothing changed yet");

        h.run(&json!([{"click": second}, {"frames": 60}])).unwrap();
        let now = shapes(&h);
        assert_eq!((fills(&h), h.app.session.undo.len()), (was.clone(), steps + 1), "{place:?}: the same fill and paint, one step");
        assert!(!before.contains(&now[0]) && now[1] == before[1] && !picking(&h), "{place:?}");

        h.app.run("drawing.sketch.edit", json!({"sketch": ids::encode(sketch)})).unwrap();
        h.app.run("sketch.delete", json!({"entities": [now[0].outer[0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames_after_preview(4);
        h.run(&json!([{"click": second}, {"frames": 60}])).unwrap();
        assert!(h.widget(tr!("ui.drawing_fill_tool.lost")).is_some(), "{place:?}: the card says the shape is gone");
        press(&mut h);
        h.run(&json!([{"click": first}, {"frames": 60}])).unwrap();
        assert_eq!(shapes(&h), before, "{place:?}: mended with the first shape");
        assert!(h.widget(tr!("ui.drawing_fill_tool.lost")).is_none(), "{place:?}");
    }
}

/// The Hatch card says when the sheet has no sketch to fill, and a line width it can't read holds the
/// click back in the card's words.
#[test]
fn the_hatch_card_says_what_it_needs() {
    let mut h = sketching(Place::Sheet);
    h.app.run("sketch.cancel", json!({})).unwrap();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"));
    h.frames_after_preview(4);
    let none = tr!("ui.drawing_fill_tool.no_sketch", command = tr!("cmd.drawing.sheet_sketch"));
    assert!(h.widget(&none).is_some(), "{none}");
    h.step(&json!({"key": "Escape"})).unwrap();

    let mut h = sketching(Place::Sheet);
    h.app.run("sketch.rectangle.two_point", json!({"p0": [20, 20], "p1": [60, 40]})).unwrap();
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"));
    h.frames_after_preview(4);
    let field = crate::scenario::rect_of("drawing:fill:pen").unwrap().center();
    h.step(&json!({"click": [field.x, field.y]})).unwrap();
    h.step(&json!({"text": "thick"})).unwrap();
    h.frames(30);
    let at = on_page(&mut h, 40.0, 30.0);
    h.run(&json!([{"click": at}, {"frames": 4}])).unwrap();
    assert!(fills(&h).is_empty(), "a width that isn't one makes no fill");
}

/// A shape with too many holes to hatch says so in the card's words, at the click and at a solid fill's OK, and
/// takes a solid fill.
#[test]
fn a_shape_with_too_many_holes_to_hatch_takes_a_solid_fill() {
    use solidcraft_engine::doc::drawing::FillPaint;
    let mut h = sketching(Place::Sheet);
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [130, 130]})).unwrap();
    for n in 0..100 {
        let center = [16.0 + 12.0 * f64::from(n % 10), 16.0 + 12.0 * f64::from(n / 10)];
        h.app.run("sketch.circle.center", json!({"center": center, "radius": 3})).unwrap();
    }
    assert!(crate::drawing_workspace::start(&mut h.app, "drawing.hatch"));
    h.frames_after_preview(4);
    let said = |h: &Harness| h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
    let choose = |h: &mut Harness, pattern: &str| {
        let row = tr!("ui.drawing_fill_tool.pattern");
        h.run(&json!([{"click": {"handle": "drawing:fill:pattern"}}, {"frames": 3}, {"click": {"handle": format!("dialog:{row}:{pattern}")}}, {"frames": 3}]))
            .unwrap();
    };
    let at = on_page(&mut h, 22.0, 22.0);
    h.run(&json!([{"click": at}, {"frames": 60}])).unwrap();
    assert!(fills(&h).is_empty());
    assert_eq!(said(&h), tr!("ui.drawing_fill_tool.too_many_holes"));
    choose(&mut h, tr!("ui.drawing_fill_tool.solid"));
    h.run(&json!([{"click": at}, {"frames": 60}, {"key": "Escape"}, {"frames": 60}])).unwrap();
    assert!(matches!(fills(&h)[..], [(_, _, FillPaint::Solid)]), "{:?}", fills(&h));

    // Its own card refuses the pattern the same way, and stays open.
    h.app.status = None;
    h.run(&json!([{"click": at}, {"frames": 60}])).unwrap();
    choose(&mut h, tr!("ui.drawing_fill_tool.lines"));
    h.step(&json!({"widget": tr!("ui.heading_ok")})).unwrap();
    h.frames_after_preview(4);
    assert_eq!(said(&h), tr!("ui.drawing_fill_tool.too_many_holes"));
    assert!(matches!(fills(&h)[..], [(_, _, FillPaint::Solid)]), "{:?}", fills(&h));
}

/// The Sheet Sketch button on a sheet with a view waits for a click: on the view, lit under the
/// pointer, the sketch is the view's; beside it, or over it with Ctrl held, the sheet's. Esc and the
/// right button put the tool away with nothing made. A selected view, or a sheet with no views,
/// needs no click.
#[test]
fn the_sheet_sketch_button_asks_what_to_sketch_on() {
    use solidcraft_engine::doc::drawing::Owner;
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
    crate::workspace::enter(&mut h.app, "drawing").unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.frames(4);
    let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
    let owner = |h: &Harness| h.app.session.active_sheet_sketch.as_ref().map(|open| open.owner);
    let waits = |h: &Harness| crate::drawing_workspace::placing_sheet_sketch(&h.app);
    let press = |h: &mut Harness| {
        h.app.ui.tab = "DRAWING LAYOUT".into();
        h.app.start("drawing.sheet_sketch");
        h.frames(4);
    };
    let finish = |h: &mut Harness| {
        h.app.run("sketch.cancel", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.frames_after_preview(4);
    };
    press(&mut h);
    assert_eq!((waits(&h), owner(&h)), (false, Some(Owner::Sheet(sheet))), "a sheet with no views is all there is");
    finish(&mut h);

    let made = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [150, 150]})).unwrap();
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames_after_preview(4);
    let paper = crate::scenario::rect_of("sheet:paper").unwrap();
    let size = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap().scene.size_mm;
    let at = |x: f64, y: f64| [paper.left() + paper.width() * (x / size.x) as f32, paper.bottom() - paper.height() * (y / size.y) as f32];
    let (on_view, beside) = (at(155.0, 150.5), at(150.0, 220.0));

    for (what, click, expected) in [
        ("on the view", json!({"click": on_view}), Owner::View(view)),
        ("beside it", json!({"click": beside}), Owner::Sheet(sheet)),
        ("over it with Ctrl", json!({"click": on_view, "ctrl": true}), Owner::Sheet(sheet)),
    ] {
        press(&mut h);
        assert_eq!((waits(&h), owner(&h)), (true, None), "{what}: the tool waits");
        h.run(&json!([click, {"frames": 4}])).unwrap();
        assert_eq!((waits(&h), owner(&h)), (false, Some(expected)), "{what}");
        assert!(crate::sketch_view::tool_solved(&h.app).is_some_and(|solved| solved.sketch.curves.is_empty()), "{what}: the click draws nothing");
        finish(&mut h);
    }

    let record = h.app.session.drawing("test").unwrap().clone();
    for leave in [json!({"key": "Escape"}), json!({"click": on_view, "button": "right"})] {
        press(&mut h);
        h.run(&json!([{"move": on_view}, {"frames": 2}, leave, {"frames": 4}])).unwrap();
        assert_eq!((waits(&h), owner(&h)), (false, None), "{leave}");
        assert_eq!(h.app.session.drawing("test").unwrap(), &record, "{leave}: nothing is made");
    }

    let drawing = record.id;
    h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Drawing { drawing, object: view }]})).unwrap();
    h.frames(2);
    press(&mut h);
    assert_eq!((waits(&h), owner(&h)), (false, Some(Owner::View(view))), "a selected view is the answer");
}

/// The Sketch options panel on a sheet says what its sizes are, and leaves out what only a sketch of
/// the model has.
#[test]
fn the_options_panel_on_a_sheet_says_what_its_sizes_are() {
    let model = ["Look At", "Slice"];
    for (place, note) in [
        (Place::Sheet, "Dimensions here are the sizes printed on paper."),
        (PLACES[2], "Dimensions here are the model’s real sizes, drawn at the view’s scale."),
    ] {
        let mut h = sketching(place);
        h.frames(3);
        assert!(h.widget(note).is_some(), "{place:?}: {}", h.call("ui.inspect", json!({})));
        assert!(model.iter().all(|label| h.widget(label).is_none()), "{place:?}");
    }
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.frames(6);
    assert!(model.iter().all(|label| h.widget(label).is_some()), "{}", h.call("ui.inspect", json!({})));
}

/// Move's window on a sheet has the handles it has in the model: dragging one shows where the line
/// will go, and OK moves it there in one undo step.
#[test]
fn move_on_a_sheet_has_its_handles_and_shows_the_result() {
    for place in PLACES {
        let mut h = sketching(place);
        h.app.run("sketch.line", json!({"points": [[10, 10], [40, 10]], "infer": false})).unwrap();
        h.frames(3);
        let steps = h.app.session.undo.len();
        h.run(&json!([{"start": "sketch.move"}, {"click": at([18.0, 10.0])}, {"frames": 3}])).unwrap();
        let [x, y] = h.at(&json!({"handle": "move_y"})).unwrap_or_else(|err| panic!("{place:?}: no Move handles: {err}"));
        h.run(&json!([{"drag": [[x, y], [x, y - 60.0]], "steps": 6}, {"frames": 3}])).unwrap();
        h.settle();
        let shown = h.app.preview.sketches.first().unwrap_or_else(|| panic!("{place:?}: no preview: {:?}", h.app.preview.error));
        let [curve] = shown.curves[..] else { panic!("{place:?}: {:?}", shown.curves) };
        let pts = shown.sketch.sketch.polyline(curve);
        let (from, to) = (pts.first().unwrap(), pts.last().unwrap());
        assert!(from.y > 11.0 && (from.y - to.y).abs() < 1e-9 && (from.x - 10.0).abs() < 1e-6, "{place:?}: {from:?} {to:?}");
        assert!(close(lines(&h)[0][0], [10.0, 10.0], 1e-9), "{place:?}: a drag changes nothing before OK");
        let expected = [from.x, from.y];
        h.run(&json!([{"key": "Enter"}, {"frames": 3}])).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{place:?}: {:?}", h.app.status);
        assert!(close(lines(&h)[0][0], expected, 1e-6), "{place:?}: {:?}, not {expected:?}", lines(&h));
        assert_eq!(h.app.session.undo.len(), steps + 1, "{place:?}");
    }
}

/// A preview of a sheet's sketch holds only what changes in it, and one that can't be made says why.
#[test]
fn a_sheet_preview_holds_only_the_sketch() {
    let mut h = sketching(Place::Sheet);
    h.app.run("sketch.line", json!({"points": [[10, 10], [40, 10]], "ids": ["low"], "infer": false})).unwrap();
    let colors = crate::preview::colors(&h.app);
    let moved = ("sketch.move".to_string(), json!({"entities": ["low"], "translate": [0, 5]}));
    let built = crate::preview::compute(&h.app.session, &[moved], colors).unwrap();
    assert_eq!(built.sketches.len(), 1);
    assert!(built.interaction.is_none() && built.replaced.is_empty());
    let missing = ("sketch.move".to_string(), json!({"entities": ["nope"], "translate": [0, 5]}));
    assert!(crate::preview::compute(&h.app.session, &[missing], colors).is_err());
}
