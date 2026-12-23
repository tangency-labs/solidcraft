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
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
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

fn close(got: [f64; 2], want: [f64; 2], within: f64) -> bool {
    (got[0] - want[0]).hypot(got[1] - want[1]) <= within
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

/// A view's sketch is seen where it prints: half size and turned with its view.
#[test]
fn a_views_sketch_is_seen_at_its_views_scale_and_turn() {
    let (sin, cos) = 17.5_f64.to_radians().sin_cos();
    let mut h = sketching(Place::View("1:2", 17.5));
    let mut paper = |point: [f64; 2]| {
        let [x, y] = h.at(&at(point)).unwrap();
        crate::drawing_sheet_page::paper_under(&h.app, pos2(x as f32, y as f32)).unwrap().1
    };
    let (origin, along, up) = (paper([0.0, 0.0]), paper([40.0, 0.0]), paper([0.0, 40.0]));
    assert!(close([along.x - origin.x, along.y - origin.y], [20.0 * cos, 20.0 * sin], 0.01), "{origin:?} {along:?}");
    assert!(close([up.x - origin.x, up.y - origin.y], [-20.0 * sin, 20.0 * cos], 0.01), "{origin:?} {up:?}");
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
    h.run(&json!([{"click": at([20.0, 17.5])}, {"frames": 2}])).unwrap();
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
        let before = h.app.session.doc.clone();
        h.app.status = None;
        h.app.start(spec.id);
        h.frames(2);
        let opened = h.app.tool.is_some() || h.app.dialog.is_some() || h.app.session.active_sheet_sketch.is_none();
        let answered = h.app.status.is_some() || !std::sync::Arc::ptr_eq(&before, &h.app.session.doc);
        if !opened && !answered {
            silent.push(format!("{}: nothing happened", spec.id));
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}
