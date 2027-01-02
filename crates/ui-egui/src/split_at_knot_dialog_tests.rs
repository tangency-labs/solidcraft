//! The Split at Knot window: the value it reads from the click, the typed one that takes its place,
//! what it says for a face without knots, and Edit Feature.
//!
//! The sheet is one spline face: the wave through (0, 0), (20, 10), (40, 0) and (60, 10) pulled up
//! 40 mm. Its U runs from 0 to 3 along the wave with knots at 1 and 2, where it goes through the
//! points in between, and its V from 0 to 40 up it.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, apply_commands, face_sel, run_dialog};
use crate::dialogs_surface::Surf;
use crate::test_support::app_with_script as app_with;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, IDENTITY, NetDirections};

fn wavy_sheet() -> SolveApp {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Wave"}},
        {"command": "sketch.spline.fit_point", "params": {"points": [[0, 0], [20, 10], [40, 0], [60, 10]]}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let curve = app.session.doc.sketch(app.session.doc.features[0].id).unwrap().curves[0].id.clone();
    app.session.execute("surface.extrude", &json!({"sketch": "Wave", "curves": [curve], "distance": 40, "body_name": "Sheet"})).unwrap();
    app
}

fn start(app: &mut SolveApp, sels: Vec<Sel>) -> Dialog {
    app.session.selection = sels;
    app.start("surface.split_at_knot");
    app.dialog.clone().unwrap()
}

fn set(d: &mut Dialog, v: usize, typed: &str) {
    let Kind::Surface(Surf::SplitAtKnot { direction, position }) = &mut d.kind else { panic!("expected the Split at Knot dialog") };
    (*direction, *position) = (v, typed.into());
}

fn split(app: &mut SolveApp, direction: &str, value: f64) -> u64 {
    let params = json!({"body": "Sheet", "face": [30, 5, 20], "direction": direction, "value": value});
    app.session.execute("surface.split_at_knot", &params).unwrap()["feature"].as_u64().unwrap()
}

/// The middle of the wave, (30, 5, 20), is U 1.5 and V 20, and a click on the point (40, 0) is the
/// knot U 2. A typed number, with a point or a comma, takes the click's place. A position that is no
/// number, a missing face and a flat face each say what to do.
#[test]
fn the_dialog_reads_its_position_from_the_click() {
    let mut app = wavy_sheet();
    let middle = face_sel(&app.session, Vec3::new(30.0, 5.0, 20.0)).unwrap();
    let mut d = start(&mut app, vec![middle.clone()]);
    assert_eq!((d.inputs.len(), d.inputs[0].accept, d.inputs[0].multi), (1, crate::selection::FACES, false));
    assert_eq!(d.inputs[0].items, vec![middle]);
    let expected = |direction: &str, value: f64| -> Vec<(String, Value)> {
        vec![("surface.split_at_knot".into(), json!({"body": "Sheet", "face": [30.0, 5.0, 20.0], "direction": direction, "value": value}))]
    };
    for (v, typed, sent) in
        [(0, "", expected("u", 1.5)), (1, "", expected("v", 20.0)), (0, "0.75", expected("u", 0.75)), (1, " 12,5 ", expected("v", 12.5))]
    {
        set(&mut d, v, typed);
        assert_eq!(apply_commands(&app, &d).unwrap(), sent, "{v} {typed:?}");
    }
    set(&mut d, 0, "half");
    assert_eq!(apply_commands(&app, &d).unwrap_err(), crate::face_knots::NO_POSITION);

    set(&mut d, 0, "");
    // The crest is on the surface but off the facets drawn for it, which `face_sel` measures to.
    d.inputs[0].items = vec![Sel::Face { body: "Sheet".into(), index: 0, point: Vec3::new(40.0, 0.0, 20.0) }];
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["value"], json!(2.0));
    d.inputs[0].items.clear();
    assert_eq!(apply_commands(&app, &d).unwrap_err(), "select the face to split first");
    app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Block"})).unwrap();
    d.inputs[0].items = vec![face_sel(&app.session, Vec3::new(102.0, 2.0, 5.0)).unwrap()];
    assert_eq!(apply_commands(&app, &d).unwrap_err(), crate::face_knots::NO_KNOTS);
}

/// OK splits the one face in two, and a new window starts without the last face's position but with
/// its direction.
#[test]
fn ok_splits_the_face_and_the_position_is_not_remembered() {
    let mut app = wavy_sheet();
    app.preferences.remember_dialog_values = true;
    let face = face_sel(&app.session, Vec3::new(30.0, 5.0, 20.0)).unwrap();
    let mut d = start(&mut app, vec![face]);
    set(&mut d, 1, "12.5");
    run_dialog(&mut app, &d).unwrap();
    assert_eq!(app.session.model.state().body("Sheet").unwrap().body.face_count(), 2);
    crate::dialogs::remember(&mut app, &d);
    app.dialog = None;
    let d = start(&mut app, Vec::new());
    let Kind::Surface(Surf::SplitAtKnot { direction, position }) = &d.kind else { panic!("expected the Split at Knot dialog") };
    assert_eq!((*direction, position.as_str()), (1, ""));
}

/// Edit Feature shows the saved value as a typed one: OK on the unchanged window leaves the feature
/// exactly as it was saved, and one value changed changes that value alone.
#[test]
fn it_reopens_with_its_saved_values() {
    for (direction, value) in [("u", 1.123_456_789_f64), ("v", 10.0)] {
        let mut app = wavy_sheet();
        let id = split(&mut app, direction, value);
        let saved = app.session.doc.feature(id).unwrap().kind.clone();

        app.edit_feature(id);
        let d = app.dialog.take().unwrap();
        let Kind::Surface(Surf::SplitAtKnot { position, .. }) = &d.kind else { panic!("expected the Split at Knot dialog") };
        assert_eq!(*position, value.to_string());
        run_dialog(&mut app, &d).unwrap();
        assert_eq!(app.session.doc.feature(id).unwrap().kind, saved, "{direction}: an unchanged OK");

        app.edit_feature(id);
        let mut d = app.dialog.take().unwrap();
        let Kind::Surface(Surf::SplitAtKnot { position, .. }) = &mut d.kind else { panic!("expected the Split at Knot dialog") };
        *position = "0.5".into();
        run_dialog(&mut app, &d).unwrap();
        let mut expected = saved;
        let FeatureKind::SurfaceSplitAtKnot { value, .. } = &mut expected else { panic!("a Split at Knot") };
        *value = 0.5;
        assert_eq!(app.session.doc.feature(id).unwrap().kind, expected, "{direction}: one value changed");
    }
}

/// A saved split follows a face whose U and V an earlier edit swapped, and only then.
#[test]
fn a_saved_direction_follows_a_swapped_face() {
    let mut app = wavy_sheet();
    let id = split(&mut app, "u", 1.5);
    let FeatureKind::SurfaceSplitAtKnot { face, made_on, .. } = app.session.doc.feature(id).unwrap().kind.clone() else { panic!("a Split at Knot") };
    // Back to the face that was split.
    app.session.execute("edit.undo", &json!({})).unwrap();
    let swapped = |made_on: &_| crate::face_knots::swapped(&app.session, "Sheet", None, face.0, made_on);
    assert!(!swapped(&made_on));
    // As it was made on the same face with U and V the other way round: the net, its sense and the
    // way the two run.
    let mut turned = made_on;
    std::mem::swap(&mut turned.degree.u, &mut turned.degree.v);
    std::mem::swap(&mut turned.count.u, &mut turned.count.v);
    std::mem::swap(&mut turned.knots.u, &mut turned.knots.v);
    turned.same_sense = turned.same_sense.map(|same| !same);
    turned.runs = turned.runs.map(|NetDirections { u, v }| NetDirections { u: v, v: u });
    assert!(turned.runs.is_some() && swapped(&turned));
}

/// A named face that is gone is not replaced by the one at its place: no window opens on it.
#[test]
fn another_face_is_not_taken_for_a_saved_one_that_is_gone() {
    let mut app = wavy_sheet();
    let id = split(&mut app, "u", 1.5);
    let kind = app.session.doc.feature(id).unwrap().kind.clone();
    app.session.execute("edit.undo", &json!({})).unwrap();
    let open = |names: &[String]| crate::dialogs_surface::for_feature(&app, &kind, &IDENTITY, names).is_some();
    assert!(open(&[]), "a face saved without a name is found by its point");
    assert!(!open(&["F99:gone".to_string()]));
}
