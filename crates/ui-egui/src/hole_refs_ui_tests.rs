//! A Single hole placed by distances from reference edges, through the window (#37): pick the
//! face, pick two edges (each distance is measured from the pick), type the distances (one in
//! the dialog, one in its box on the canvas), OK. The hole sits at those distances; Edit Feature
//! picks the edges again with their distances, and moving the hole's place measures them again.
//! A Cylinder standing on a picked face takes reference edges the same way (#6380), and so does a
//! Cone (#24230). A round edge
//! picked as Reference 1 puts the hole on its centre, moved by Offset X and Y (#18047).

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::scenario::Harness;

/// Where a world point is on screen.
fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
    h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap()
}

/// A 50 × 40 × 10 plate from the origin, seen from the top.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h
}

/// The open Hole dialog's reference distances.
fn distances(h: &Harness) -> [String; 2] {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Hole { opts, .. }) => opts.refs.distance.clone(),
        _ => panic!("the hole dialog is open"),
    }
}

/// Where the open dialog places the hole (its face pick).
fn place(h: &Harness) -> Vec3 {
    match h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()) {
        Some(Sel::Face { point, .. }) => *point,
        other => panic!("a face place, not {other:?}"),
    }
}

/// The edge picked into the open dialog's input `label`.
fn picked_edge(h: &Harness, label: &str) -> Option<Vec3> {
    let d = h.app.dialog.as_ref()?;
    match d.inputs.iter().find(|i| i.label == label)?.items.first()? {
        Sel::Edge { point, .. } => Some(*point),
        _ => None,
    }
}

/// Replace the text of the field at `handle` with `text`.
fn type_into(h: &mut Harness, handle: &str, text: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
    h.frames(2);
}

/// Whether the model holds material at `p`.
fn solid_at(h: &Harness, p: Vec3) -> bool {
    h.app.session.model.state().bodies.iter().any(|b| b.body.classify_point(p).unwrap() == solidcraft_engine::kernel::PointClass::Inside)
}

/// #34880 review: Edit Feature of a hole placed in an inch design by edge distances written as
/// fractions (`3/8`, `1/2`), or by a circle's offsets (`-1/2`, `1/4`), puts the dialog's hole
/// where the feature built it: the fractions read in inches, as the feature reads them. Read
/// as millimetres, the dialog put the first hole at (50.3, 0.375) and the second at
/// (37.6, 9.775), and OK unchanged would have sent that place. Then a distance typed as a bare
/// number moves it in inches, as OK places it.
#[test]
fn editing_a_hole_placed_by_fractions_in_an_inch_design_keeps_its_place() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("solid.box", json!({"length": "2 in", "width": "1 in", "height": "0.5 in", "corner": [0, 0, 0]})).unwrap();
    let edges = json!([{"edge": [25.4, 0, 12.7], "distance": "3/8"}, {"edge": [50.8, 12.7, 12.7], "distance": "1/2"}]);
    h.app.run("solid.hole", json!({"position": [25.4, 12.7, 12.7], "diameter": "0.25 in", "depth": "0.25 in", "references": edges})).unwrap();
    let circle = json!([{"circle": [41.275, 9.525, 12.7], "offset": ["-1/2", "1/4"]}]);
    h.app.run("solid.hole", json!({"position": [25.4, 12.7, 12.7], "diameter": "0.125 in", "depth": "0.25 in", "references": circle})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let holes: Vec<_> = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. })).map(|f| f.id).collect();
    assert_eq!(holes.len(), 2);
    for (id, built) in holes.iter().zip([Vec3::new(38.1, 9.525, 12.7), Vec3::new(25.4, 15.875, 12.7)]) {
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        assert!(place(&h).dist(built) < 1e-6, "hole {id:?}: the dialog's hole at {:?}, built at {built:?}", place(&h));
        if *id == holes[0] {
            type_into(&mut h, "dialog:Distance 1", "0.5");
            assert!(place(&h).dist(Vec3::new(38.1, 12.7, 12.7)) < 1e-6, "0.5 typed is 0.5 in from the front edge: {:?}", place(&h));
        }
        h.app.dialog = None;
        h.frames(2);
    }
}

#[test]
fn a_hole_is_placed_by_its_distances_from_two_edges() {
    let mut h = plate();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    assert!(place(&h).dist(Vec3::new(30.0, 25.0, 10.0)) < 0.5, "the face is picked where clicked: {:?}", place(&h));
    let picked = place(&h);
    // The reference inputs come after the face; picking an edge measures its distance from the
    // pick, and the second input takes the next edge.
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    let front = screen(&mut h, Vec3::new(25.0, 0.0, 10.0));
    h.step(&json!({"click": front})).unwrap();
    h.frames(2);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "the left edge is Reference 1: {:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "the front edge is Reference 2: {:?}", picked_edge(&h, "Reference 2"));
    let measured = distances(&h);
    let value = |s: &str| h.app.session.doc.eval(s, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((value(&measured[0]) - picked.x).abs() < 1e-3 && (value(&measured[1]) - picked.y).abs() < 1e-3, "{measured:?} from {picked:?}");
    // The distances show on the canvas, each with a box to type in.
    assert!(h.at(&json!({"handle": "canvas:Distance 1"})).is_ok() && h.at(&json!({"handle": "canvas:Distance 2"})).is_ok());
    // Typed in the dialog and on the canvas: the hole goes there.
    type_into(&mut h, "dialog:Distance 1", "10 mm");
    type_into(&mut h, "canvas:Distance 2", "12 mm");
    assert_eq!(distances(&h), ["10 mm", "12 mm"]);
    assert!(place(&h).dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "the hole moved to its distances: {:?}", place(&h));
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Hole { position, references, .. } = &f.kind else { panic!("the last feature is a hole: {}", f.kind.type_name()) };
    assert!(position.0.dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "{position:?}");
    assert_eq!(references.iter().map(|r| r.distance.to_string()).collect::<Vec<_>>(), ["10 mm", "12 mm"]);
    assert!(h.app.session.model.result(f.id).is_some_and(|r| r.error.is_none()));
    assert!(
        !solid_at(&h, Vec3::new(10.0, 12.0, 8.0)) && solid_at(&h, Vec3::new(30.0, 25.0, 8.0)),
        "drilled at (10, 12), not where the face was picked"
    );

    // Edit Feature: the edges picked again with their distances, the hole where they put it.
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 2"));
    assert_eq!(distances(&h), ["10.00 mm", "12.00 mm"]);
    assert!(place(&h).dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "{:?}", place(&h));
    // The hole moved on its face (a new pick, or its handle dragged): the distances follow.
    if let Some(Sel::Face { point, .. }) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()).and_then(|i| i.items.first_mut()) {
        *point = Vec3::new(20.0, 30.0, 10.0);
    }
    h.frames(2);
    assert_eq!(distances(&h), ["20.00 mm", "30.00 mm"]);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(20.0, 30.0, 8.0)) && solid_at(&h, Vec3::new(10.0, 12.0, 8.0)), "the edit moved the hole to (20, 30)");
}

/// #10693: a measured distance reads at the document's precision, while OK still sends the
/// measured value, not the rounded one.
#[test]
fn a_measured_distance_shows_the_document_precision_but_keeps_its_model_value() {
    let mut h = plate();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    h.frames(2);
    // A face pick lands a hair off the whole millimetre, as a real pick does.
    let exact = 20.000000868569572;
    if let Some(Sel::Face { point, .. }) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()).and_then(|i| i.items.first_mut()) {
        *point = Vec3::new(exact, 30.0, 10.0);
    }
    h.frames(2);
    assert_eq!(distances(&h)[0], "20.00 mm");
    h.step(&json!({"widget": "OK"})).unwrap();
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Hole { references, .. } = &f.kind else { panic!("the last feature is a hole") };
    let text = references[0].distance.to_string();
    let value = h.app.session.doc.eval(&text, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((value - exact).abs() < 1e-9, "OK keeps the measured distance, not the rounded text: {text}");
}

/// #10693: a comma decimal literal stored on a reference reads at the document's precision.
#[test]
fn a_comma_decimal_reference_distance_shows_the_document_precision() {
    let mut h = plate();
    h.app
        .run(
            "solid.hole",
            json!({
                "position": [30.0, 25.0, 10.0],
                "diameter": 5,
                "depth": 6,
                "references": [
                    {"edge": [0.0, 20.0, 10.0], "distance": "29,99999999999999 mm"},
                    {"edge": [25.0, 0.0, 10.0], "distance": "25,000001373022986 mm"},
                ],
            }),
        )
        .unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    assert_eq!(distances(&h), ["30.00 mm", "25.00 mm"]);
}

/// Reference edges place one hole: with places on two faces, OK says to pick one.
#[test]
fn reference_edges_place_one_hole() {
    let mut h = plate();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    // A second hole on another face (the bottom), as a pick there would place it.
    let d = h.app.dialog.as_mut().unwrap();
    let Some(Sel::Face { body, index, .. }) = d.inputs[0].items.first().cloned() else { panic!("a face place") };
    d.inputs[0].items.push(Sel::Face { body, index: index + 1, point: Vec3::new(40.0, 10.0, 0.0) });
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let err = crate::dialogs::apply_commands(&h.app, d).unwrap_err();
    assert!(err.contains("one hole"), "{err}");
}

/// #18047: a reference edge whose distance box is empty (a circular edge has nothing to measure)
/// is left out of the command, which no longer refuses the hole for an empty distance.
#[test]
fn a_reference_edge_with_an_empty_distance_is_left_out() {
    let mut h = plate();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    h.frames(2);
    if let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.refs.distance[0].clear();
    }
    let d = h.app.dialog.as_ref().unwrap();
    let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
    let (name, params) = &commands[0];
    assert_eq!(name, "solid.hole");
    assert!(!params.to_string().contains("\"distance\":\"\""), "no empty distance is sent: {params}");
}

/// A number typed straight after an edge pick is that edge's distance, not the diameter.
#[test]
fn a_number_typed_after_an_edge_pick_sets_its_distance() {
    let mut h = plate();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    h.frames(2);
    h.step(&json!({"text": "7 mm"})).unwrap();
    h.frames(2);
    assert_eq!(distances(&h)[0], "7 mm");
    assert!((place(&h).x - 7.0).abs() < 1e-6, "the hole is 7 mm from the left edge: {:?}", place(&h));
    let Some(Kind::Hole { diameter, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the hole dialog") };
    assert_eq!(diameter, "5 mm", "the diameter is left as it was");
}

/// Without value boxes in the view (#9479), the distance's row in the command window takes the
/// number typed after an edge pick, as its box would.
#[test]
fn without_value_boxes_a_number_typed_after_an_edge_pick_sets_its_distance() {
    let mut h = plate();
    h.app.preferences.value_boxes_in_view = false;
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    h.frames(2);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_hole_ref_area", 0usize)))).is_none(), "a distance box in the view");
    h.step(&json!({"text": "7 mm"})).unwrap();
    h.frames(2);
    assert_eq!(distances(&h)[0], "7 mm");
    assert!((place(&h).x - 7.0).abs() < 1e-6, "the hole is 7 mm from the left edge: {:?}", place(&h));
    let Some(Kind::Hole { diameter, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the hole dialog") };
    assert_eq!(diameter, "5 mm", "the diameter is left as it was");
}

/// The open Cylinder dialog's reference distances and where it stands.
fn cylinder_dialog(h: &Harness) -> ([String; 2], Vec3) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Primitive { cmd: "solid.cylinder", refs, at: Some((p, _)), .. }) => (refs.distance.clone(), *p),
        other => panic!("the cylinder dialog is open on a face: {other:?}"),
    }
}

/// With the mouse alone: pick the top face, start Cylinder, pick two edges (each distance
/// measured from the pick), OK. Typing a distance moves the base; Edit Feature picks the edges
/// again.
#[test]
fn a_cylinder_is_placed_by_its_distances_from_two_edges() {
    let mut h = plate();
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"start": "solid.cylinder"})).unwrap();
    h.frames(2);
    let (_, picked) = cylinder_dialog(&h);
    assert!(picked.dist(Vec3::new(30.0, 25.0, 10.0)) < 0.5, "it stands where the face was picked: {picked:?}");
    // Reference 1 takes the first edge picked, Reference 2 the next.
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    let front = screen(&mut h, Vec3::new(25.0, 0.0, 10.0));
    h.step(&json!({"click": front})).unwrap();
    h.frames(2);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 2"));
    let (measured, _) = cylinder_dialog(&h);
    let value = |s: &str| h.app.session.doc.eval(s, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((value(&measured[0]) - picked.x).abs() < 1e-3 && (value(&measured[1]) - picked.y).abs() < 1e-3, "{measured:?} from {picked:?}");
    assert!(h.at(&json!({"handle": "canvas:Distance 1"})).is_ok() && h.at(&json!({"handle": "canvas:Distance 2"})).is_ok());
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Cylinder { references, .. } = &f.kind else { panic!("the last feature is a cylinder: {}", f.kind.type_name()) };
    assert_eq!(references.len(), 2);
    assert_eq!(f.edge_names.len(), 2);
    assert!(h.app.session.model.result(f.id).is_some_and(|r| r.error.is_none()));

    // Edit Feature (with the face selected): the edges again with their distances, each input
    // once; a typed distance moves the base.
    let top = crate::dialogs::face_sel(&h.app.session, Vec3::new(45.0, 35.0, 10.0)).unwrap();
    h.app.session.selection = vec![top];
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    let labels: Vec<&str> = h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect();
    assert_eq!(labels, ["Face", "Reference 1", "Reference 2", "Target Bodies"]);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 2"));
    assert_eq!(cylinder_dialog(&h).0, measured);
    type_into(&mut h, "dialog:Distance 1", "10 mm");
    type_into(&mut h, "canvas:Distance 2", "12 mm");
    assert!(cylinder_dialog(&h).1.dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "{:?}", cylinder_dialog(&h).1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(solid_at(&h, Vec3::new(10.0, 12.0, 12.0)) && !solid_at(&h, Vec3::new(picked.x, picked.y, 12.0)), "the edit moved it to (10, 12)");
}

/// Started with nothing selected, the Cylinder stands at the origin until a face is clicked;
/// then its edges are picked, all with the mouse.
#[test]
fn a_cylinder_started_first_takes_its_face_then_its_edges() {
    let mut h = plate();
    h.step(&json!({"start": "solid.cylinder"})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    // Target Bodies come with the Join the window's operation check chooses for a cylinder over
    // the plate (#6901). The check runs off the window thread and its answer lands on whichever
    // frame it is ready, within these two on a loaded machine: they are not what this test is about.
    let labels: Vec<&str> = d.inputs.iter().map(|i| i.label).filter(|l| *l != "Target Bodies").collect();
    assert_eq!(labels, ["Face", "Reference 1", "Reference 2"]);
    assert!(matches!(d.kind, Kind::Primitive { at: None, .. }), "nothing picked: at the origin");
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let (_, picked) = cylinder_dialog(&h);
    assert!(picked.dist(Vec3::new(30.0, 25.0, 10.0)) < 0.5, "it stands where the face was clicked: {picked:?}");
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    let front = screen(&mut h, Vec3::new(25.0, 0.0, 10.0));
    h.step(&json!({"click": front})).unwrap();
    h.frames(2);
    assert!(picked_edge(&h, "Reference 1").is_some() && picked_edge(&h, "Reference 2").is_some());
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::Cylinder { references, .. } = &f.kind else { panic!("the last feature is a cylinder") };
    assert_eq!(references.len(), 2);
}

/// The open Cone dialog's reference distances and where it stands.
fn cone_dialog(h: &Harness) -> ([String; 2], Vec3) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Primitive { cmd: "solid.cone", refs, at: Some((p, _)), .. }) => (refs.distance.clone(), *p),
        other => panic!("the cone dialog is open on a face: {other:?}"),
    }
}

/// The Cone as the Cylinder (#24230), with the mouse alone: started with nothing selected, click
/// the top face, then two edges (each distance measured from the click), OK. Edit Feature picks
/// the edges again, and a typed distance moves the base.
#[test]
fn a_cone_is_placed_by_its_distances_from_two_edges() {
    let mut h = plate();
    h.step(&json!({"start": "solid.cone"})).unwrap();
    h.frames(2);
    let labels: Vec<&str> = h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect();
    assert_eq!(labels, ["Face", "Reference 1", "Reference 2", "Target Bodies"]);
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let (_, picked) = cone_dialog(&h);
    assert!(picked.dist(Vec3::new(30.0, 25.0, 10.0)) < 0.5, "it stands where the face was clicked: {picked:?}");
    let left = screen(&mut h, Vec3::new(0.0, 20.0, 10.0));
    h.step(&json!({"click": left})).unwrap();
    let front = screen(&mut h, Vec3::new(25.0, 0.0, 10.0));
    h.step(&json!({"click": front})).unwrap();
    h.frames(2);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 2"));
    let (measured, _) = cone_dialog(&h);
    let value = |s: &str| h.app.session.doc.eval(s, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((value(&measured[0]) - picked.x).abs() < 1e-3 && (value(&measured[1]) - picked.y).abs() < 1e-3, "{measured:?} from {picked:?}");
    assert!(h.at(&json!({"handle": "canvas:Distance 1"})).is_ok() && h.at(&json!({"handle": "canvas:Distance 2"})).is_ok());
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Cone { references, .. } = &f.kind else { panic!("the last feature is a cone: {}", f.kind.type_name()) };
    assert_eq!(references.len(), 2);
    assert_eq!(f.edge_names.len(), 2);
    assert!(h.app.session.model.result(f.id).is_some_and(|r| r.error.is_none()));

    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    let labels: Vec<&str> = h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect();
    assert_eq!(labels, ["Face", "Reference 1", "Reference 2", "Target Bodies"]);
    assert!(picked_edge(&h, "Reference 1").is_some_and(|p| p.x.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 1"));
    assert!(picked_edge(&h, "Reference 2").is_some_and(|p| p.y.abs() < 1e-6), "{:?}", picked_edge(&h, "Reference 2"));
    assert_eq!(cone_dialog(&h).0, measured);
    type_into(&mut h, "dialog:Distance 1", "10 mm");
    type_into(&mut h, "canvas:Distance 2", "12 mm");
    assert!(cone_dialog(&h).1.dist(Vec3::new(10.0, 12.0, 10.0)) < 1e-6, "{:?}", cone_dialog(&h).1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(solid_at(&h, Vec3::new(10.0, 12.0, 11.0)) && !solid_at(&h, Vec3::new(picked.x, picked.y, 11.0)), "the edit moved it to (10, 12)");
}

/// The whole circle about `centre`, as a click on it selects it.
fn rim_at(h: &Harness, centre: Vec3) -> Sel {
    let state = h.app.session.model.state();
    for b in &state.bodies {
        for index in 0..b.mesh().edges.len() {
            if crate::dialogs::edge_circle(&h.app.session, &b.name, index).is_some_and(|(c, ..)| c.dist(centre) < 1e-6) {
                let point = crate::selection::polyline_mid(&b.mesh().edges[index]);
                return Sel::Edge { body: b.name.clone(), index, point };
            }
        }
    }
    panic!("no round edge about {centre:?}")
}

/// Where the open Cylinder or Cone stands, with the way it points.
fn stands_at(h: &Harness) -> Option<(Vec3, Option<Vec3>)> {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Primitive { at, .. }) => *at,
        other => panic!("a primitive's window is open: {other:?}"),
    }
}

/// A round edge selected before the window opens places the Cylinder and the Cone on the face it
/// bounds, at its centre, and is their Reference 1, as clicking that face and then the edge does.
/// The body follows the edge.
#[test]
fn a_round_edge_selected_first_places_the_cylinder_and_the_cone() {
    for cmd in ["solid.cylinder", "solid.cone"] {
        let mut h = plate();
        // A Ø16 boss 5 mm high on the plate, about (20, 15).
        h.app.run("solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join"})).unwrap();
        let boss = h.app.session.doc.features.last().unwrap().id;
        h.settle();
        h.app.session.selection = vec![rim_at(&h, Vec3::new(20.0, 15.0, 15.0))];
        h.step(&json!({"start": cmd})).unwrap();
        h.frames(2);
        let (at, normal) = stands_at(&h).unwrap_or_else(|| panic!("{cmd} takes the round edge selected first"));
        assert!(at.dist(Vec3::new(20.0, 15.0, 15.0)) < 1e-6, "{cmd} stands at the edge's centre: {at:?}");
        assert!(normal.is_some_and(|n| n.dist(Vec3::Z) < 1e-9), "{cmd} stands on the boss: {normal:?}");
        assert!(picked_edge(&h, "Reference 1").is_some());
        // As after the two clicks in the window: a click on the face leaves it on the centre.
        let top = screen(&mut h, Vec3::new(23.0, 18.0, 15.0));
        h.step(&json!({"click": top})).unwrap();
        h.frames(2);
        assert!(stands_at(&h).is_some_and(|(p, _)| p.dist(Vec3::new(20.0, 15.0, 15.0)) < 1e-6), "{:?}", stands_at(&h));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let f = h.app.session.doc.features.last().unwrap().clone();
        let (FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. }) = &f.kind else { panic!("{}", f.kind.type_name()) };
        assert!(matches!(references.as_slice(), [r] if r.circle.is_some()), "{references:?}");
        assert!(solid_at(&h, Vec3::new(20.0, 15.0, 25.0)) && !solid_at(&h, Vec3::new(1.0, 1.0, 15.0)), "{cmd} is on the boss, not at the origin");
        // The boss moves, and what stands on its edge goes with it.
        h.app.run("timeline.edit", json!({"feature": boss, "set": {"base": [32, 24, 10]}})).unwrap();
        assert!(h.app.session.model.result(f.id).is_some_and(|r| r.error.is_none()));
        assert!(solid_at(&h, Vec3::new(32.0, 24.0, 25.0)) && !solid_at(&h, Vec3::new(20.0, 15.0, 25.0)), "{cmd} followed the edge");
    }
}

/// The round edge selected first is of a boss on a side face, of a hole's mouth and of a seam with
/// no flat face beside it; a straight edge still waits for its face, and an edited cylinder keeps
/// its own place.
#[test]
fn a_round_edge_selected_first_gives_the_side_it_is_on() {
    let mut h = plate();
    h.app.run("solid.cylinder", json!({"base": [50, 20, 5], "axis": [1, 0, 0], "radius": 3, "height": 6, "operation": "join"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [10, 10, 0], "axis": [0, 0, 1], "radius": 4, "height": 10, "operation": "cut"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [100, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "new"})).unwrap();
    h.app
        .run("solid.cone", json!({"base": [100, 0, 10], "axis": [0, 0, 1], "radius": 5, "top_radius": 2, "height": 6, "operation": "join"}))
        .unwrap();
    h.settle();
    let cases = [
        (Vec3::new(56.0, 20.0, 5.0), Some(Vec3::X), true),
        (Vec3::new(10.0, 10.0, 10.0), Some(Vec3::Z), true),
        (Vec3::new(10.0, 10.0, 0.0), Some(-Vec3::Z), true),
        (Vec3::new(100.0, 0.0, 10.0), None, false),
    ];
    for (centre, out, kept) in cases {
        h.app.session.selection = vec![rim_at(&h, centre)];
        h.step(&json!({"start": "solid.cylinder"})).unwrap();
        h.frames(2);
        let (at, normal) = stands_at(&h).unwrap_or_else(|| panic!("the edge about {centre:?} is taken"));
        assert!(at.dist(centre) < 1e-6, "{at:?} for {centre:?}");
        assert!(normal.zip(out).map_or(normal.is_none() && out.is_none(), |(a, b)| a.dist(b) < 1e-9), "{normal:?} for {centre:?}");
        assert_eq!(picked_edge(&h, "Reference 1").is_some(), kept, "{centre:?}");
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1.get("references").is_some(), kept, "{commands:?}");
        assert!(h.app.session.preview(&commands).is_ok(), "{commands:?}");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.app.dialog = None;
    }
    // A straight edge has no centre: the window waits for the face it is measured on.
    let front =
        h.app.session.model.state().bodies[0].mesh().edges.iter().position(|e| e.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9));
    let (body, index) = (h.app.session.model.state().bodies[0].name.clone(), front.unwrap());
    h.app.session.selection = vec![Sel::Edge { body, index, point: Vec3::new(25.0, 0.0, 10.0) }];
    h.step(&json!({"start": "solid.cylinder"})).unwrap();
    h.frames(2);
    assert_eq!(stands_at(&h), None);
    assert!(picked_edge(&h, "Reference 1").is_some());
    h.app.dialog = None;
    // Edit Feature opens on the feature's own place, whatever is selected.
    let f = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Cylinder { .. })).unwrap().id;
    h.app.session.selection = vec![rim_at(&h, Vec3::new(10.0, 10.0, 10.0))];
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f}})).unwrap();
    h.frames(4);
    assert!(stands_at(&h).is_none_or(|(p, _)| p.dist(Vec3::new(50.0, 20.0, 5.0)) < 1e-6), "{:?}", stands_at(&h));
    assert!(picked_edge(&h, "Reference 1").is_none());
}

/// Clicked into, a pick field keeps the keyboard until a click picks something (#10428): a click
/// that picks nothing (off the model) leaves it waiting and says what it is for, instead of giving
/// the keyboard to Diameter; the next click on a face fills it. Each placement field of the
/// primitives says what it is for.
#[test]
fn a_pick_field_clicked_into_waits_for_its_pick_and_says_what_it_takes() {
    let mut h = plate();
    h.step(&json!({"start": "solid.cylinder"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    h.frames(2);
    let off = screen(&mut h, Vec3::new(-8.0, 20.0, 0.0));
    h.step(&json!({"click": off})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.active, d.awaiting_pick), (0, true), "Face still waits for its pick");
    assert!(d.inputs[0].items.is_empty(), "nothing was picked off the model");
    assert_eq!(d.pick_refused, Some("dialog.cylinder_face_tip"));
    assert!(crate::scenario::rect_of("dialog:pick_refused").is_some(), "the note shows under the form");
    assert_eq!(h.ctx.memory(|m| m.focused()), None, "no value field took the keyboard");
    let at = screen(&mut h, Vec3::new(30.0, 25.0, 10.0));
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert!(cylinder_dialog(&h).1.dist(Vec3::new(30.0, 25.0, 10.0)) < 0.5, "the face is picked: {:?}", cylinder_dialog(&h).1);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.awaiting_pick, d.pick_refused), (false, None));

    for (cmd, face) in [("solid.cylinder", "dialog.cylinder_face_tip"), ("solid.cone", "dialog.cone_face_tip")] {
        let tips: Vec<_> = crate::hole_refs::cylinder_inputs(cmd).iter().map(|i| i.tip).collect();
        assert_eq!(tips, [Some(face), Some("dialog.reference_edge_tip"), Some("dialog.reference_edge_tip")], "{cmd}");
    }
    for cmd in ["solid.box", "solid.sphere", "solid.torus"] {
        let tips: Vec<_> = crate::primitive_placement::inputs(cmd).iter().map(|i| i.tip).collect();
        assert_eq!(tips, [Some("dialog.primitive_point_tip")], "{cmd}");
    }
    for id in ["dialog.cylinder_face_tip", "dialog.cone_face_tip", "dialog.reference_edge_tip", "dialog.primitive_point_tip"] {
        assert_ne!(solidcraft_ui_text::tr_by_id(id), id, "{id} is in the catalog");
    }
}

/// The note a refused click leaves goes once the pick field stops waiting (#10428): when a value
/// field is clicked into, and when a marquee takes something into the field; a marquee that takes
/// nothing leaves the field waiting and the note shown. A new note scrolls into view once.
#[test]
fn a_pick_fields_note_goes_with_a_value_field_or_a_marquee_that_takes_something() {
    let note_shown = egui::Id::unique("sc_dialog_pick_refused_shown");
    let mut h = plate();
    h.step(&json!({"start": "solid.cylinder"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    h.frames(2);
    let off = screen(&mut h, Vec3::new(-8.0, 20.0, 0.0));
    h.step(&json!({"click": off})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().pick_refused, Some("dialog.cylinder_face_tip"));
    assert_eq!(h.ctx.data(|m| m.get_temp::<&'static str>(note_shown)), Some("dialog.cylinder_face_tip"), "the note was scrolled to");
    h.step(&json!({"click": {"handle": "dialog:ui.diameter"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.awaiting_pick, d.pick_refused), (false, None), "a value field clicked into ends the wait and its note");
    assert!(crate::scenario::rect_of("dialog:pick_refused").is_none(), "the note is gone");

    let d = h.app.dialog.as_mut().unwrap();
    d.active = 0;
    d.awaiting_pick = true;
    d.pick_refused = Some("dialog.cylinder_face_tip");
    d.take_box(&h.app.session, Vec::new(), false);
    assert_eq!((d.awaiting_pick, d.pick_refused), (true, Some("dialog.cylinder_face_tip")), "a marquee that takes nothing keeps both");
    let face = Sel::Face { body: "Body".into(), index: 0, point: Vec3::new(30.0, 25.0, 10.0) };
    d.take_box(&h.app.session, vec![face], false);
    assert!(!d.inputs[0].items.is_empty(), "the marquee took the face");
    assert_eq!((d.awaiting_pick, d.pick_refused), (false, None), "a marquee that takes something ends the wait and its note");
}

/// At the viewport wall a reference box's ordinary clamp can cover the feature's placement
/// marker. Both Hole and Cylinder keep the real marker exposed and the distance editable.
#[test]
fn floating_reference_fields_leave_hole_and_cylinder_placement_markers_clear() {
    for command in ["solid.hole", "solid.cylinder"] {
        let mut h = plate();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.app.preferences.placement_handles = true;
        h.app.preferences.hole_moves = true;
        h.step(&json!({"start":command})).unwrap();
        if command == "solid.cylinder" {
            h.step(&json!({"click":{"handle":"dialog:Face"}})).unwrap();
        }
        h.step(&json!({"click":{"world":[40,12,10]}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Reference 1"}})).unwrap();
        h.step(&json!({"click":{"world":[50,20,10]}})).unwrap();
        h.frames(4);
        assert!(picked_edge(&h, "Reference 1").is_some_and(|p| (p.x - 50.0).abs() < 1e-6));
        let view = h.app.viewport.rect.unwrap();
        let window = h.app.viewport.dialog_rect.unwrap();
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        let delta = egui::vec2(view.left() + 20.0 - window.left(), view.top() + 40.0 - window.top());
        h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
        h.frames(24);
        h.app.cam.target = Vec3::new(40.0, 12.0, 10.0);
        h.frames(3);
        let marker_name = if command == "solid.hole" { "hole:0" } else { "primitive:position" };
        let marker = crate::scenario::handle_at(marker_name).expect("the actual placement marker");
        let px = 2.0 * h.app.cam.half_height() / f64::from(view.height());
        h.app.cam.target += h.app.cam.basis().0 * (f64::from(marker.x - (view.right() - 60.0)) * px);
        h.frames(24);
        let marker = crate::scenario::handle_at(marker_name).unwrap();
        let dialog = h.app.dialog.as_ref().unwrap();
        let grips = crate::place_gizmo::value_box_obstacles(&h.app, dialog);
        let grip = grips.iter().find(|r| r.contains(marker)).expect("the actual marker's registered hit region");
        let area = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_hole_ref_area", 0usize)))).expect("the actual reference value box");
        // Prove the wall-clamped position without marker clearance would overlap this grip.
        let foot = screen(&mut h, Vec3::new(50.0, 12.0, 10.0));
        let naive = egui::Rect::from_min_size(egui::pos2(foot[0] as f32 + 10.0, foot[1] as f32 - area.height() * 0.5), area.size());
        let naive = egui::Rect::from_min_size(naive.min.clamp(view.min, (view.max - naive.size()).max(view.min)), naive.size());
        assert!(naive.intersects(*grip), "{command}: fixture must exercise a box clamped over the actual marker: {naive:?}, {grip:?}");
        assert!(!area.intersects(*grip), "{command}: field {area:?} covers actual placement grip {grip:?}");
        let design = h.app.session.doc.to_json();
        type_into(&mut h, "canvas:Distance 1", "7 mm");
        let actual = if command == "solid.hole" { distances(&h)[0].clone() } else { cylinder_dialog(&h).0[0].clone() };
        assert_eq!(actual, "7 mm", "{command}: reference input keeps its own text target");
        assert_eq!(h.app.session.doc.to_json(), design, "typing into a preview does not commit the feature");
    }
}

/// The open Hole dialog's circle offsets.
fn offsets(h: &Harness) -> [String; 2] {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Hole { opts, .. }) => opts.refs.offset.clone(),
        _ => panic!("the hole dialog is open"),
    }
}

#[test]
fn a_round_edge_puts_the_hole_on_its_centre() {
    let mut h = plate();
    // A Ø16 boss 5 mm high on the plate, about (20, 15).
    h.app.run("solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join"})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let at = screen(&mut h, Vec3::new(22.0, 17.0, 15.0));
    h.step(&json!({"click": at})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
    let rim = screen(&mut h, Vec3::new(28.0, 15.0, 15.0));
    h.step(&json!({"click": rim})).unwrap();
    h.frames(2);
    assert!(picked_edge(&h, "Reference 1").is_some(), "the boss's top edge is Reference 1");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[d.active].label, "Reference 1", "the next edge pick goes to Reference 1, not to the hidden Reference 2");
    // The hole jumps onto the centre; the offsets take the place of Distance 1 and Reference 2.
    assert!(place(&h).dist(Vec3::new(20.0, 15.0, 15.0)) < 1e-6, "the hole is on the boss's centre: {:?}", place(&h));
    assert_eq!(offsets(&h), ["0.00 mm", "0.00 mm"]);
    assert!(h.at(&json!({"handle": "dialog:Offset Z"})).is_err(), "a hole starts on its face: no Z");
    assert!(h.at(&json!({"handle": "dialog:Offset X"})).is_ok(), "Offset X has a row");
    assert!(h.at(&json!({"handle": "dialog:Distance 1"})).is_err() && h.at(&json!({"handle": "dialog:Reference 2"})).is_err());
    // A typed offset moves it.
    type_into(&mut h, "dialog:Offset X", "3 mm");
    assert!(place(&h).dist(Vec3::new(23.0, 15.0, 15.0)) < 1e-6, "the offset moved the hole: {:?}", place(&h));
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Hole { position, references, .. } = &f.kind else { panic!("the last feature is a hole: {}", f.kind.type_name()) };
    assert!(position.0.dist(Vec3::new(23.0, 15.0, 15.0)) < 1e-6, "{position:?}");
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].circle.as_ref().map(|o| o.x.to_string()), Some("3 mm".into()), "{references:?}");

    // Edit Feature: the circle picked again with its offsets, the hole where they put it.
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    assert!(picked_edge(&h, "Reference 1").is_some());
    assert_eq!(offsets(&h)[0], "3.00 mm");
    assert!(place(&h).dist(Vec3::new(23.0, 15.0, 15.0)) < 1e-6, "{:?}", place(&h));
    // A click on the face moves the hole and measures the offsets again, and so does the next
    // one: the Face pick stays active, as Reference 2 is hidden.
    for (p, want) in [(Vec3::new(18.0, 19.0, 15.0), ["-2.00 mm", "4.00 mm"]), (Vec3::new(22.0, 12.0, 15.0), ["2.00 mm", "-3.00 mm"])] {
        let at = screen(&mut h, p);
        h.step(&json!({"click": at})).unwrap();
        h.frames(3);
        assert_eq!(offsets(&h), want, "a click at {p:?} moves the hole there");
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[d.active].label, "Face", "the next face click moves it again");
    }
}

/// #34880 review: a parameter changed while a hole on the origin is being edited moves the
/// placement with it. A hole placed `P`, 5 from the origin with `P` = 5 mm is opened for editing,
/// and `P` is set to 15 mm meanwhile: the placement goes to (15, 5), where the hole's references
/// put it now. Before the fix the marker stayed at (5, 5) while the references said `P`. (OK
/// itself is refused after a change of the design during the edit, as on `main`.)
#[test]
fn a_parameter_changed_during_an_edit_moves_the_holes_placement() {
    let mut h = plate();
    h.app.run("parameters.add", json!({"name": "P", "expression": "5", "unit": "mm"})).unwrap();
    h.app
        .run("solid.hole", json!({"position": [5, 5, 10], "diameter": 2, "depth": 4, "references": [{"origin": true, "offset": ["P", 5]}]}))
        .unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    let p = place(&h);
    assert!((p.x - 5.0).abs() < 1e-6 && (p.y - 5.0).abs() < 1e-6, "opened at (5, 5): {p:?}");
    h.app.run("parameters.change", json!({"name": "P", "expression": "15"})).unwrap();
    h.frames(4);
    let p = place(&h);
    assert!((p.x - 15.0).abs() < 1e-6 && (p.y - 5.0).abs() < 1e-6, "the placement follows P: {p:?}");
}

/// #34880 review: a parameter that moves a kept reference edge while its hole is being edited
/// moves the point the edit holds for that edge, which OK sends to find it: a hole 5 from the
/// plate's right edge and 7 from the X axis, the plate grown from 50 to 60 mm long meanwhile,
/// holds the edge's point at x = 60, on the edge where it is now. Before the fix it kept x = 50,
/// where the edge was, and an edge nearer that point would have taken the hole.
#[test]
fn a_parameter_that_moves_a_kept_edge_moves_its_point() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "L", "expression": "50", "unit": "mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "L", "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.app
        .run(
            "solid.hole",
            json!({"position": [45, 7, 10], "diameter": 2, "depth": 4, "references": [{"edge": [50, 20, 10], "distance": 5}, {"axis": "x", "distance": 7}]}),
        )
        .unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    let kept = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Hole { opts, .. }) => opts.refs.kept_points(),
        _ => panic!("the hole dialog is open"),
    };
    assert!((kept(&h)[0].x - 50.0).abs() < 1e-6, "opened on the edge at x = 50: {:?}", kept(&h));
    h.app.run("parameters.change", json!({"name": "L", "expression": "60"})).unwrap();
    h.frames(4);
    assert!((kept(&h)[0].x - 60.0).abs() < 1e-6, "the kept point follows the edge: {:?}", kept(&h));
}

/// #34880 review: a parameter that moves the face under a hole placed from the origin, while the
/// hole is being edited, takes the placement marker onto the face where it is now: a hole 5, 5
/// from the origin on a plate `H` = 10 mm high, `H` set to 15 meanwhile, has its marker at
/// z = 15 and its origin reference kept. Before the fix the marker stayed at z = 10, inside the
/// plate, and the next drag started from there.
#[test]
fn a_parameter_that_moves_the_face_under_an_origin_hole_moves_its_marker_onto_it() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "H", "expression": "10", "unit": "mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": "H", "corner": [0, 0, 0]})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.app.run("solid.hole", json!({"position": [5, 5, 10], "diameter": 2, "depth": 4, "references": [{"origin": true, "offset": [5, 5]}]})).unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    let p = place(&h);
    assert!((p.z - 10.0).abs() < 1e-6, "opened on the top at z = 10: {p:?}");
    h.app.run("parameters.change", json!({"name": "H", "expression": "15"})).unwrap();
    h.frames(4);
    let p = place(&h);
    assert!((p.x - 5.0).abs() < 1e-6 && (p.y - 5.0).abs() < 1e-6 && (p.z - 15.0).abs() < 1e-6, "the marker is on the top at z = 15: {p:?}");
    let g = h.app.session.doc.features.iter().find(|g| g.id == f.id).unwrap();
    let FeatureKind::Hole { references, .. } = &g.kind else { panic!("a hole") };
    assert!(references.len() == 1 && references[0].datum.is_some(), "the origin reference is kept: {references:?}");
}

/// #34880 review: an edge selected before Edit Feature does not replace a hole's saved origin
/// reference. Edit Feature fills the Reference inputs from the selection, and OK sends a picked
/// edge in place of the saved references. A hole 5, 5 from the origin, opened with the plate's
/// front edge selected and OK'd at once, keeps its origin reference and stays at (5, 5); before
/// the fix the edge filled Reference 1 and replaced the origin.
#[test]
fn an_edge_selected_before_an_edit_leaves_the_holes_origin_reference() {
    let mut h = plate();
    h.app.run("solid.hole", json!({"position": [5, 5, 10], "diameter": 2, "depth": 4, "references": [{"origin": true, "offset": [5, 5]}]})).unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    let front = crate::dialogs::edge_sel(&h.app.session, Vec3::new(25.0, 0.0, 10.0)).unwrap();
    h.app.session.selection = vec![front];
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    assert_eq!(picked_edge(&h, "Reference 1"), None, "the selected edge is no pick of the edit");
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let g = h.app.session.doc.features.iter().find(|g| g.id == f.id).unwrap();
    let FeatureKind::Hole { references, .. } = &g.kind else { panic!("a hole") };
    assert!(references.len() == 1 && references[0].datum.is_some(), "the origin reference is kept: {references:?}");
    assert!(!solid_at(&h, Vec3::new(5.0, 5.0, 8.0)) && solid_at(&h, Vec3::new(25.0, 3.0, 8.0)), "the hole is still at (5, 5)");
}

/// #34880 review: a saved origin offset of bare numbers is in millimetres, and Edit Feature then
/// OK unchanged sends it that way after the design is switched to inches. A hole 5, 5 mm from the
/// origin of the 50 × 40 mm plate stays there; sent bare, the check read 5 in (127 mm), past the
/// plate, and refused the OK with "the origin reference's offset puts the hole off its face".
#[test]
fn a_saved_bare_origin_offset_stays_in_millimetres_in_an_inch_design() {
    let mut h = plate();
    h.app.run("solid.hole", json!({"position": [5, 5, 10], "diameter": 2, "depth": 4, "references": [{"origin": true, "offset": [5, 5]}]})).unwrap();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(5.0, 5.0, 8.0)) && solid_at(&h, Vec3::new(25.0, 3.0, 8.0)), "the hole is still at (5, 5) mm");
}

/// #34880 review: a Cylinder whose base holds parameters, edited on its face and OK'd unchanged,
/// keeps the base as written, so a later change of the parameter still moves it. The peg at
/// (bx, by) = (20, 15) on the plate moves to (30, 15) when bx becomes 30 mm; sent as the
/// evaluated point, the base was frozen at (20, 15).
#[test]
fn a_cylinder_whose_base_holds_parameters_keeps_them_when_edited() {
    let mut h = plate();
    h.app.run("parameters.add", json!({"name": "bx", "expression": "20 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "by", "expression": "15 mm"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": ["bx", "by", 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join"})).unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let g = h.app.session.doc.features.iter().find(|g| g.id == f.id).unwrap();
    let FeatureKind::Cylinder { base, .. } = &g.kind else { panic!("a cylinder") };
    assert_eq!(base[0].as_str(), "bx", "the base keeps its parameter: {base:?}");
    h.app.run("parameters.change", json!({"name": "bx", "expression": "30 mm"})).unwrap();
    h.settle();
    assert!(solid_at(&h, Vec3::new(30.0, 15.0, 12.5)) && !solid_at(&h, Vec3::new(20.0, 15.0, 12.5)), "the peg follows bx");
}

#[test]
fn a_saved_circle_offset_keeps_its_exact_value_when_edited() {
    let mut h = plate();
    h.app.run("solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join"})).unwrap();
    h.app
        .run(
            "solid.hole",
            json!({"position": [23.004, 15, 15], "diameter": 5, "depth": 4, "references": [{"circle": [28, 15, 15], "offset": ["3.004 mm", 0]}]}),
        )
        .unwrap();
    h.settle();
    let f = h.app.session.doc.features.last().unwrap().clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    // The field shows the document's precision; the hole stays where the exact offset puts it.
    assert_eq!(offsets(&h)[0], "3.00 mm");
    assert!(place(&h).dist(Vec3::new(23.004, 15.0, 15.0)) < 1e-6, "{:?}", place(&h));
    // OK without an edit keeps 3.004 mm.
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let g = h.app.session.doc.features.iter().find(|g| g.id == f.id).unwrap();
    let FeatureKind::Hole { references, .. } = &g.kind else { panic!("a hole") };
    assert_eq!(references[0].circle.as_ref().map(|o| o.x.to_string()), Some("3.004 mm".into()), "{references:?}");

    // Typed to 3.01 mm and back to 3.00 mm, the field is the user's: the hole is at 3 mm.
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.id}})).unwrap();
    h.frames(4);
    type_into(&mut h, "dialog:Offset X", "3.01 mm");
    type_into(&mut h, "dialog:Offset X", "3.00 mm");
    assert!(place(&h).dist(Vec3::new(23.0, 15.0, 15.0)) < 1e-6, "{:?}", place(&h));
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let f = h.app.session.doc.features.iter().find(|g| g.id == f.id).unwrap();
    let FeatureKind::Hole { references, .. } = &f.kind else { panic!("a hole") };
    assert_eq!(references[0].circle.as_ref().map(|o| o.x.to_string()), Some("3.00 mm".into()), "{references:?}");
}

/// #34880 review: a Cylinder in a component moved 100 mm along +x, its base at that component's
/// (20, 15, 10), is edited on the face of the part it stands on. A plate of the root design has a
/// face at the same numbers and was taken instead, for a base of numbers and one of a parameter.
#[test]
fn a_cylinder_in_a_moved_component_is_edited_on_its_own_face() {
    for x in [json!(20), json!("bx")] {
        let mut h = plate();
        h.app.run("parameters.add", json!({"name": "bx", "expression": "20 mm"})).unwrap();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [x, 15, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join"})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let occurrence = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        let picked: Vec<String> = h.app.dialog.as_ref().unwrap().inputs[0]
            .items
            .iter()
            .filter_map(|i| if let Sel::Face { body, .. } = i { Some(body.clone()) } else { None })
            .collect();
        assert!(picked.len() == 1 && picked[0].starts_with("Top"), "the face of the part, not of the root's plate: {picked:?}");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert!(solid_at(&h, Vec3::new(20.0, 15.0, 12.5)), "the cylinder keeps its place on its part");
    }
}

/// #34880 review: a cylinder or a cone on a part is edited on the part's own face where a body of
/// the root, made earlier, has a face at the same place: the block Under stands from x = 100, where
/// the component of the part Top is moved to, and both tops are at z = 10. The window showed the
/// face of Under. OK then leaves the boss on Top.
#[test]
fn a_cylinder_is_edited_on_its_own_part_where_another_body_shares_the_face() {
    for (command, params) in [
        ("solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join"})),
        ("solid.cone", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 2, "top_radius": 1, "height": 5, "operation": "join"})),
    ] {
        let mut h = plate();
        let under = json!({"length": 50, "width": 40, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Under"});
        h.app.run("solid.box", under).unwrap();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Top"})).unwrap();
        h.app.run(command, params).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let occurrence = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        let items = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        assert!(
            matches!(items.as_slice(), [Sel::Face { body, .. }] if body.starts_with("Top")),
            "{command}: the face of the part, not of the block at the same place: {items:?}"
        );
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let edited = h.app.session.doc.features.iter().find(|g| g.id == id).unwrap();
        assert_eq!(edited.component, h.app.session.doc.occurrences[0].component, "{command}: it stays the part's");
    }
}

/// #34880 review: a Cylinder whose base and axis hold parameters, in a component moved 100 mm
/// along +x or turned a quarter about X, keeps them through Edit Feature and an OK with nothing
/// changed: `bx` set to 30 mm then moves it on its part. Its saved base, in the part's frame, was
/// compared with the place in the world, so OK froze it at 20 mm.
#[test]
fn a_cylinder_of_formulas_in_a_moved_component_keeps_them_when_edited() {
    for place in [json!({"translate": [100, 0, 0]}), json!({"axis": [1, 0, 0], "angle": "90 deg"})] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "bx", "expression": "20 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "tip", "expression": "0 deg"})).unwrap();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
        h.app
            .run(
                "solid.cylinder",
                json!({"base": ["bx", 15, 10], "axis": ["sin(tip)", 0, "cos(tip)"], "radius": 2, "height": 5, "operation": "join"}),
            )
            .unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let mut moved = place.clone();
        moved["occurrence"] = json!(h.app.session.doc.occurrences[0].id);
        h.app.run("occurrence.move", moved).unwrap();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{place}: OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let g = h.app.session.doc.features.iter().find(|g| g.id == id).unwrap();
        let FeatureKind::Cylinder { base, axis, .. } = &g.kind else { panic!("a cylinder") };
        assert_eq!(base[0].as_str(), "bx", "{place}: the base keeps its parameter: {base:?}");
        assert!(axis[2].as_str().contains("cos(tip)"), "{place}: the axis keeps its parameter: {axis:?}");
        h.app.run("parameters.change", json!({"name": "bx", "expression": "30 mm"})).unwrap();
        h.settle();
        assert!(
            solid_at(&h, Vec3::new(30.0, 15.0, 12.5)) && !solid_at(&h, Vec3::new(20.0, 15.0, 12.5)),
            "{place}: the cylinder follows bx on its part"
        );
    }
}

/// #34880 review: a Cylinder whose base holds a formula beside a reference edge, as an earlier
/// version could save it, keeps the formula through Edit Feature and an OK with nothing changed.
/// It stands 9 mm in from the plate's front edge, and `bx` places it along that edge: set to 30 mm
/// it goes on moving it. OK wrote the 15 mm it had, and `bx` no longer counted.
#[test]
fn a_cylinder_of_formulas_beside_an_edge_keeps_them_when_edited() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "bx", "expression": "15 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
    let front = json!([{"edge": [25, 0, 10], "distance": 9}]);
    h.app
        .run("solid.cylinder", json!({"base": [15, 9, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": front}))
        .unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.run("timeline.edit", json!({"feature": id, "set": {"base": ["bx", 9, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let g = h.app.session.doc.features.iter().find(|g| g.id == id).unwrap();
    let FeatureKind::Cylinder { base, references, .. } = &g.kind else { panic!("a cylinder") };
    assert_eq!((base[0].as_str(), references.len()), ("bx", 1), "{base:?}");
    h.app.run("parameters.change", json!({"name": "bx", "expression": "30 mm"})).unwrap();
    h.settle();
    assert!(solid_at(&h, Vec3::new(30.0, 9.0, 12.5)) && !solid_at(&h, Vec3::new(15.0, 9.0, 12.5)), "it follows bx along the edge");
}

/// #34880 review: the same with a base that does not lie at the distance from the edge: at y = 15,
/// while the edge places the cylinder 9 mm in. The saved base was compared with that place, found to
/// be another point, and sent as numbers.
#[test]
fn a_base_of_formulas_that_its_edge_moves_is_kept_when_edited() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "bx", "expression": "15 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
    let front = json!([{"edge": [25, 0, 10], "distance": 9}]);
    h.app
        .run("solid.cylinder", json!({"base": [15, 15, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": front}))
        .unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.run("timeline.edit", json!({"feature": id, "set": {"base": ["bx", 15, 10]}})).unwrap();
    h.settle();
    assert!(solid_at(&h, Vec3::new(15.0, 9.0, 12.5)), "the edge places it");
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    h.app.run("parameters.change", json!({"name": "bx", "expression": "30 mm"})).unwrap();
    h.settle();
    assert!(solid_at(&h, Vec3::new(30.0, 9.0, 12.5)) && !solid_at(&h, Vec3::new(15.0, 9.0, 12.5)), "it follows bx along the edge");
}

/// #34880 review: a reference edge whose saved name is lost is found by its point where the part
/// is shown. A cylinder, or a hole, stands 5 mm in from the right edge (x = 50) of a plate whose
/// component is moved 100 mm along +x. With its edge's name gone, Edit Feature picks the edge at
/// x = 150 again, as evaluation finds it, and keeps the 5 mm. The saved point was looked up as if
/// it were in the world, where the plate's left edge (x = 100) is the nearest.
#[test]
fn a_reference_edge_without_its_name_is_found_where_its_part_is_shown() {
    let refs = json!([{"edge": [50, 20, 10], "distance": 5}]);
    for (command, params) in [
        ("solid.cylinder", json!({"base": [45, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": refs})),
        ("solid.hole", json!({"position": [45, 20, 10], "diameter": 4, "depth": 4, "references": refs})),
    ] {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
        h.app.run(command, params).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let occurrence = h.app.session.doc.occurrences[0].id;
        h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
        let f = std::sync::Arc::make_mut(&mut h.app.session.doc).features.iter_mut().find(|f| f.id == id).unwrap();
        assert!(f.edge_names.iter().any(|n| !n.is_empty()), "{command}: the edge had a name");
        f.edge_names.clear();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        let edge = picked_edge(&h, "Reference 1");
        assert!(edge.is_some_and(|p| (p.x - 150.0).abs() < 1e-6), "{command}: the plate's right edge, shown at x = 150: {edge:?}");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let at = |x: f64| solid_at(&h, Vec3::new(x, 20.0, if command == "solid.hole" { 8.0 } else { 12.5 }));
        assert_eq!(
            (at(45.0), at(30.0)),
            if command == "solid.hole" { (false, true) } else { (true, false) },
            "{command}: still 5 mm in from the right edge"
        );
    }
}

/// #34880 review: a kept edge without its name is looked up where its part is shown on every
/// change, too. The cylinder stands `gap` = 5 mm in from the right edge (x = 50) of a plate moved
/// 100 mm along +x, and on the X axis. Opened with the edge's name gone, the marker is at x = 145;
/// `gap` set to 12 mm meanwhile takes it to 138. The edge's point, in the part's frame once it
/// was found where it was saved, was looked up in the world, and the marker stayed.
#[test]
fn a_kept_edge_without_its_name_follows_a_parameter_on_a_moved_part() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "gap", "expression": "5 mm"})).unwrap();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "body_name": "Top"})).unwrap();
    let refs = json!([{"edge": [50, 20, 10], "distance": "gap"}, {"axis": "x", "distance": 20}]);
    h.app
        .run("solid.cylinder", json!({"base": [45, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "references": refs}))
        .unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let occurrence = h.app.session.doc.occurrences[0].id;
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
    let f = std::sync::Arc::make_mut(&mut h.app.session.doc).features.iter_mut().find(|f| f.id == id).unwrap();
    f.edge_names.clear();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    let at = |h: &Harness| h.app.dialog.as_ref().and_then(crate::hole_refs::place).unwrap();
    assert!((at(&h).x - 145.0).abs() < 1e-6, "opened 5 mm in from the edge: {:?}", at(&h));
    h.app.run("parameters.change", json!({"name": "gap", "expression": "12 mm"})).unwrap();
    h.frames(4);
    assert!((at(&h).x - 138.0).abs() < 1e-6 && (at(&h).y - 20.0).abs() < 1e-6, "the marker follows gap: {:?}", at(&h));
}

/// #34880 review: the Hole dialog measures its references on the bodies the hole cuts, as
/// evaluation does, not on another body over the same place. Plate B (100 x 60 x 10) and plate A
/// (100 x 40 x 10, made first) lie in the same place, their front edges and tops in one. A hole
/// that cuts B alone stands 20 mm from the front edge; 50 mm from it is on B but past A, and the
/// marker goes there, as OK drills it. Before, the face of A was measured, 50 mm was off it, and
/// the marker stayed at 20 mm. So for a hole that names B, one given B in Target Bodies while it
/// is edited, and a new one in B's component, which cuts that component's bodies by default.
#[test]
fn a_hole_is_measured_on_the_body_it_cuts_not_on_one_that_overlaps_it() {
    for case in ["names B", "given B", "new in B's part"] {
        let new = case == "new in B's part";
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        let plate =
            |width: f64, name: &str| json!({"length": 100, "width": width, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": name});
        h.app.run("solid.box", plate(40.0, "A")).unwrap();
        if new {
            h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        }
        h.app.run("solid.box", plate(60.0, "B")).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
        h.settle();
        if new {
            h.step(&json!({"start": "solid.hole"})).unwrap();
            let at = screen(&mut h, Vec3::new(50.0, 20.0, 10.0));
            h.step(&json!({"click": at})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:Reference 1"}})).unwrap();
            let front = screen(&mut h, Vec3::new(30.0, 0.0, 10.0));
            h.step(&json!({"click": front})).unwrap();
        } else {
            let cuts = if case == "names B" { "B" } else { "A" };
            h.app
                .run(
                    "solid.hole",
                    json!({"position": [50, 20, 10], "diameter": 4, "depth": 4, "participants": [cuts], "references": [{"edge": [50, 0, 10], "distance": 20}]}),
                )
                .unwrap();
            h.settle();
            let id = h.app.session.doc.features.last().unwrap().id;
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        }
        h.frames(4);
        assert!(
            picked_edge(&h, "Reference 1").is_some_and(|p| p.y.abs() < 1e-6),
            "{case}: the front edge is Reference 1: {:?}",
            picked_edge(&h, "Reference 1")
        );
        if case == "given B" {
            let targets = h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == crate::dialogs::targets::TARGETS).unwrap();
            targets.items = vec![Sel::Body { name: "B".into() }];
            h.frames(2);
        }
        type_into(&mut h, "dialog:Distance 1", "50 mm");
        h.frames(2);
        assert!((place(&h).y - 50.0).abs() < 1e-6, "{case}: the marker is 50 mm from the edge, on B: {:?}", place(&h));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{case}: OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let bored = |h: &Harness, name: &str, y: f64| {
            let st = h.app.session.model.state();
            let body = &st.bodies.iter().find(|b| b.name.starts_with(name)).unwrap().body;
            body.classify_point(Vec3::new(place_x(h), y, 8.0)).unwrap() != solidcraft_engine::kernel::PointClass::Inside
        };
        assert!(bored(&h, "B", 50.0) && !bored(&h, "B", 20.0) && !bored(&h, "A", 20.0), "{case}: drilled into B at 50 mm alone");
    }
}

/// The x of the last hole's place.
fn place_x(h: &Harness) -> f64 {
    match &h.app.session.doc.features.last().unwrap().kind {
        FeatureKind::Hole { position, .. } => position.0.x,
        other => panic!("the last feature is a hole: {}", other.type_name()),
    }
}
