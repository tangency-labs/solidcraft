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

/// With two Model tiles side by side, the hole's marker takes a drag inside the shown tile. Panned to
/// where it would lie over the other tile, it is not painted there, and a press there is that tile's.
#[test]
fn a_hole_marker_takes_no_press_over_the_other_tile() {
    let mut h = plate();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    h.app.preferences.placement_handles = true;
    h.app.preferences.hole_moves = true;
    // Placed in the single view, where the dialog is clear of the plate.
    h.step(&json!({"start": "solid.hole"})).unwrap();
    h.step(&json!({"click": {"world": [20, 15, 10]}})).unwrap();
    h.frames(4);
    assert!(place(&h).dist(Vec3::new(20.0, 15.0, 10.0)) < 0.5, "the hole is placed where clicked: {:?}", place(&h));
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    h.frames(10);
    let shown = h.app.viewport.rect.unwrap();
    // The dialog goes to the tile's corner, clear of the marker in its middle.
    let window = h.app.viewport.dialog_rect.expect("the dialog is open");
    let title = crate::scenario::handle_at("dialog:title").expect("the dialog's title");
    let to = title + (shown.min + egui::vec2(20.0, 40.0) - window.min);
    h.call("ui.drag", json!({"x0": title.x, "y0": title.y, "x1": to.x, "y1": to.y, "steps": 8}));
    // Past the double-click time.
    h.frames(40);
    let (other, card) = h.app.viewport.cards[0];
    let pressed = |h: &Harness, at: egui::Pos2| h.ctx.widget_hits_at(at).drag.expect("something takes a drag there").rect;
    let drag = |h: &mut Harness, at: egui::Pos2| {
        h.step(&json!({"drag": [[at.x, at.y], [at.x + 40.0, at.y]], "steps": 6})).unwrap();
        h.frames(40);
    };

    let marker = crate::scenario::handle_at("hole:0")
        .unwrap_or_else(|| panic!("no marker; the hole is at {:?}, the tile is {shown:?}, the dialog {:?}", place(&h), h.app.viewport.dialog_rect));
    assert!(shown.shrink(40.0).contains(marker), "the marker lies in the shown tile: {marker:?}, {shown:?}");
    assert!(!crate::shell::covered(&h.app, marker), "no panel lies over it: {marker:?}");
    assert_ne!(pressed(&h, marker), shown, "the marker takes the press, not the view behind it");
    let before = place(&h);
    drag(&mut h, marker);
    let moved = place(&h);
    assert!(moved.x > before.x + 1.0, "the drag moves the hole: {before:?} -> {moved:?}");

    // Pan the shown tile until its marker projects onto the middle of the other one.
    let marker = crate::scenario::handle_at("hole:0").unwrap();
    let px = 2.0 * h.app.cam.half_height() / f64::from(shown.height());
    h.app.cam.target += h.app.cam.basis().0 * (f64::from(marker.x - card.center().x) * px);
    h.frames(24);
    let marker = crate::scenario::handle_at("hole:0").unwrap();
    // The middle of a tile is clear of its header, its compass and its navigation bar.
    let middle = egui::Rect::from_center_size(card.center(), card.size() * 0.5);
    assert!(middle.contains(marker), "the marker lies over the other tile: {marker:?}, {card:?}");
    assert!(!shown.contains(marker) && !crate::shell::covered(&h.app, marker), "{marker:?}, {shown:?}");
    assert_eq!(pressed(&h, marker), card, "the other tile takes the press");
    drag(&mut h, marker);
    assert_eq!(place(&h), moved, "the hidden marker does not move the hole");
    assert_eq!(h.app.docs.views.active().id, other, "the press went to the other tile");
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

/// Whether `p` lies in an opening of the placed part: in the world, inside the box around a body
/// and not in its material.
fn drilled_at(h: &Harness, p: Vec3) -> bool {
    let st = crate::open_meshing::session_world(&h.app.session);
    let inside = |q: Vec3| st.bodies.iter().any(|b| b.body.classify_point(q).unwrap() == solidcraft_engine::kernel::PointClass::Inside);
    // Material a hole's width away on every side: an opening in the part, not the space around it.
    let around = [Vec3::X, Vec3::Y, Vec3::Z].iter().filter(|a| inside(p + **a * 4.0) && inside(p - **a * 4.0)).count();
    !inside(p) && around >= 2
}

/// A hole in a component that stands moved, moved and turned, or tipped over reopens with its
/// edges and their distances, a distance typed there moves it, and OK keeps it (#45602).
#[test]
fn a_hole_in_a_moved_component_reopens_with_its_edges() {
    type World = fn(f64, f64, f64) -> Vec3;
    let cases: [(&str, [f64; 3], f64, World); 3] = [
        ("moved", [0.0, 0.0, 1.0], 0.0, |x, y, z| Vec3::new(200.0 + x, y, z)),
        ("turned", [0.0, 0.0, 1.0], 90.0, |x, y, z| Vec3::new(200.0 - y, x, z)),
        ("tipped", [1.0, 0.0, 0.0], 90.0, |x, y, z| Vec3::new(200.0 + x, -z, y)),
    ];
    for (case, axis, angle, world) in cases {
        let at = |x: f64, y: f64, z: f64| {
            let p = world(x, y, z);
            json!([p.x, p.y, p.z])
        };
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
        h.app
            .run("occurrence.move", json!({"occurrence": "Part:1", "translate": [200, 0, 0], "axis": axis, "angle": format!("{angle} deg")}))
            .unwrap();
        // 20 mm from the edge x = 0 and 15 mm from the edge y = 0 of the part's top.
        let references = json!([{"edge": at(0.0, 20.0, 10.0), "distance": 20}, {"edge": at(25.0, 0.0, 10.0), "distance": 15}]);
        h.app.run("solid.hole", json!({"position": at(20.0, 15.0, 10.0), "diameter": 6, "references": references})).unwrap();
        h.settle();
        let id = h.app.session.doc.features.last().unwrap().id;
        assert!(drilled_at(&h, world(20.0, 15.0, 5.0)), "{case}: drilled");
        for active in ["Part", "root"] {
            h.app.run("component.activate", json!({"component": active})).unwrap();
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
            h.frames(4);
            assert_eq!(distances(&h), ["20.00 mm", "15.00 mm"], "{case}, {active} active");
            for (label, edge) in [("Reference 1", world(0.0, 20.0, 10.0)), ("Reference 2", world(25.0, 0.0, 10.0))] {
                let picked = picked_edge(&h, label);
                assert!(picked.is_some_and(|p| p.dist(edge) < 1e-6), "{case}, {active} active, {label}: {picked:?}");
            }
            assert!(place(&h).dist(world(20.0, 15.0, 10.0)) < 1e-6, "{case}, {active} active: {:?}", place(&h));
            h.step(&json!({"widget": "OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{case}, {active} active: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
            assert!(drilled_at(&h, world(20.0, 15.0, 5.0)), "{case}, {active} active: OK without an edit keeps the hole");
        }
        // Typed again, a distance moves the hole on the part.
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        h.frames(4);
        type_into(&mut h, "dialog:Distance 1", "35 mm");
        assert!(place(&h).dist(world(35.0, 15.0, 10.0)) < 1e-6, "{case}: {:?}", place(&h));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert!(drilled_at(&h, world(35.0, 15.0, 5.0)) && !drilled_at(&h, world(20.0, 15.0, 5.0)), "{case}: the edit moved the hole");
    }
}

/// A hole on a reference circle in a turned component reopens with its circle and offset, and stays
/// where it is: the offset runs along the component's axes (#45602).
#[test]
fn a_hole_on_a_circle_in_a_turned_component_reopens_where_it_is() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [20, 15, 10], "axis": [0, 0, 1], "radius": 8, "height": 5, "operation": "join"})).unwrap();
    h.app
        .run("solid.hole", json!({"position": [23, 15, 15], "diameter": 5, "depth": 4, "references": [{"circle": [28, 15, 15], "offset": [3, 0]}]}))
        .unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [200, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    h.settle();
    let id = h.app.session.doc.features.last().unwrap().id;
    let there = Vec3::new(185.0, 23.0, 15.0);
    assert!(drilled_at(&h, there - Vec3::Z * 2.0), "drilled");
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    assert!(picked_edge(&h, "Reference 1").is_some(), "the circle is picked");
    assert_eq!(offsets(&h), ["3.00 mm", "0.00 mm"]);
    assert!(place(&h).dist(there) < 1e-6, "{:?}", place(&h));
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(drilled_at(&h, there - Vec3::Z * 2.0), "OK without an edit keeps the hole");
}

/// A hole 22 mm and 13 mm from two edges of a part, over an opening made since by a feature before
/// it, in the part moved and, for `tipped`, turned by 90° about X. The hole is `named` for the body
/// it cuts and edited from the design's root, or names none, as one made in the window, and is edited
/// in its part. Its feature, and where the model shows a point of the part.
fn hole_over_an_opening(tipped: bool, named: bool) -> (Harness, u64, impl Fn(f64, f64, f64) -> Vec3) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let part = h.app.run("component.create", json!({"name": "Base", "grounded": false})).unwrap()["occurrence"].clone();
    h.app.run("solid.box", json!({"length": 50, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Block"})).unwrap();
    let references = json!([{"edge": [0, 20, 10], "distance": 22}, {"edge": [25, 0, 10], "distance": 13}]);
    let mut hole = json!({"position": [22, 13, 10], "diameter": 6, "depth": 4, "references": references, "name": "H"});
    if named {
        hole["participants"] = json!(["Block"]);
    }
    let id = h.app.run("solid.hole", hole).unwrap()["feature"].as_u64().unwrap();
    h.app.run("solid.hole", json!({"position": [22, 13, 0], "diameter": 3, "depth": 10, "name": "Bore"})).unwrap();
    h.app.run("timeline.reorder", json!({"feature": "Bore", "before": "H"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let mut to = json!({"occurrence": part, "translate": [50, 20, 0]});
    if tipped {
        to["axis"] = json!([1, 0, 0]);
        to["angle"] = json!("90 deg");
    }
    let placed: solidcraft_engine::doc::Mat = serde_json::from_value(h.app.run("occurrence.move", to).unwrap()["transform"].clone()).unwrap();
    if !named {
        h.app.run("component.activate", json!({"component": "Base"})).unwrap();
    }
    h.settle();
    (h, id, move |x, y, z| solidcraft_engine::doc::apply_point(&placed, Vec3::new(x, y, z)))
}

/// The hole `id` as saved: its place in its part, its diameter and its references' distances.
fn saved_hole(h: &Harness, id: u64) -> (Vec3, String, Vec<String>) {
    let f = h.app.session.doc.feature(id).unwrap();
    assert!(h.app.session.model.result(id).is_some_and(|r| r.error.is_none()), "the hole is made");
    let FeatureKind::Hole { position, diameter, references, .. } = &f.kind else { panic!("a hole, not {}", f.kind.type_name()) };
    (position.0, diameter.to_string(), references.iter().map(|r| r.distance.to_string()).collect())
}

/// What the open window says of reference edges it did not find.
fn lost_references(h: &Harness) -> Option<String> {
    let texts = h.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None });
    let said = texts.into_iter().find(|t| t.contains("Reference edges not found"));
    assert_eq!(said.is_some(), crate::scenario::handle_at("dialog:lost_references").is_some(), "{said:?}");
    said
}

/// Edit Hole on the hole `id`.
fn edit_hole(h: &mut Harness, id: u64) {
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
}

/// Pick the edge of the block through `p` as the open window's reference `label`.
fn pick_edge(h: &mut Harness, label: &str, p: Vec3) {
    let edge = crate::dialogs::edge_sel_shown_on(&h.app.session, "Block", p).expect("an edge of the block");
    h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == label).expect("a reference input").items = vec![edge];
    h.frames(3);
}

/// OK in the open Hole window.
fn press_ok(h: &mut Harness) {
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

/// Edit Hole over an opening in a part that was moved and turned does not find the reference edges
/// (#46829): OK still works and leaves the hole where it is, and the window says that the edges were
/// not found, were removed and can be picked again. Cancel keeps them, and after OK they can be
/// picked again too, each measured where the part stands (#44846).
#[test]
fn edit_hole_says_which_reference_edges_it_did_not_find() {
    let (mut h, id, _) = hole_over_an_opening(true, true);
    let at = Vec3::new(22.0, 13.0, 10.0);
    let before = saved_hole(&h, id);
    assert_eq!(before.2.len(), 2, "{before:?}");

    edit_hole(&mut h, id);
    assert!(picked_edge(&h, "Reference 1").is_none() && picked_edge(&h, "Reference 2").is_none());
    let said = lost_references(&h).expect("the window says that the edges were not found");
    for part in ["Reference 1, Reference 2", "removed from this hole", "Pick them again"] {
        assert!(said.contains(part), "{part:?} in {said:?}");
    }
    h.step(&json!({"widget": "Cancel"})).unwrap();
    assert_eq!(saved_hole(&h, id), before, "Cancel keeps the hole with its edges");

    edit_hole(&mut h, id);
    let Some(Kind::Hole { diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the hole dialog") };
    *diameter = "8".into();
    h.frames(2);
    assert!(lost_references(&h).is_some(), "still said after an edit");
    press_ok(&mut h);
    let (place, diameter, references) = saved_hole(&h, id);
    assert!(place.dist(at) < 1e-6, "OK leaves the hole at {at:?}, not at {place:?}");
    assert!(diameter.starts_with('8') && references.is_empty(), "{diameter}, {references:?}");

    // Nothing is lost any more, so nothing is said.
    edit_hole(&mut h, id);
    assert_eq!(lost_references(&h), None);
}

/// The edges [`edit_hole_says_which_reference_edges_it_did_not_find`] misses, picked again in the
/// same window and in a later one: each is measured from where the part stands now, the note names
/// only the edge still missing, and OK keeps the hole on them, whether or not it names its body.
#[test]
fn lost_reference_edges_can_be_picked_again() {
    for (named, later) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("named: {named}, later: {later}");
        let (mut h, id, shown) = hole_over_an_opening(true, named);
        edit_hole(&mut h, id);
        if later {
            press_ok(&mut h);
            assert!(saved_hole(&h, id).2.is_empty());
            edit_hole(&mut h, id);
        }
        // The right edge this time, 28 mm away: not the distance that was saved.
        pick_edge(&mut h, "Reference 1", shown(50.0, 20.0, 10.0));
        let said = lost_references(&h);
        assert_eq!(said.is_some(), !later, "{case}: {said:?}");
        assert!(said.is_none_or(|said| said.contains("Reference 2") && !said.contains("Reference 1")), "only the edge still missing");
        pick_edge(&mut h, "Reference 2", shown(25.0, 0.0, 10.0));
        assert_eq!(lost_references(&h), None, "{case}");
        assert_eq!(distances(&h), ["28.00 mm", "13.00 mm"], "{case}");
        assert!(place(&h).dist(shown(22.0, 13.0, 10.0)) < 1e-6, "{case}: {:?}", place(&h));
        press_ok(&mut h);
        let (place, _, references) = saved_hole(&h, id);
        assert!(place.dist(Vec3::new(22.0, 13.0, 10.0)) < 1e-6, "{case}: {place:?}");
        assert_eq!(references.len(), 2, "{case}");
    }
}

/// In a part that is only moved, the same hole's edges are found: nothing is said, and OK keeps them.
#[test]
fn edit_hole_says_nothing_of_reference_edges_it_finds() {
    let (mut h, id, _) = hole_over_an_opening(false, true);
    let before = saved_hole(&h, id);
    edit_hole(&mut h, id);
    assert!(picked_edge(&h, "Reference 1").is_some() && picked_edge(&h, "Reference 2").is_some());
    assert_eq!(lost_references(&h), None);
    press_ok(&mut h);
    let after = saved_hole(&h, id);
    assert!(after.0.dist(before.0) < 1e-6 && after.2.len() == 2, "{after:?}");
}
