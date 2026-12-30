//! The primitives' handle: the marker places a new primitive on a face while its dialog is open,
//! moves one from Edit Feature, and an edit opened again finds it where it was moved.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;

use super::{footprint, frame, move_to};
use crate::dialogs::Kind;
use crate::scenario::Harness;
use crate::viewport::Hit;

/// An 80 × 50 × 10 plate seen from the top, with the handles on.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.preferences.placement_handles = true;
    h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    h
}

fn start(h: &mut Harness, cmd: &str) {
    h.step(&json!({"start": cmd})).unwrap();
    h.settle();
}

fn drag(h: &mut Harness, to: [f64; 3]) {
    assert!(h.at(&json!({"handle": "primitive:position"})).is_ok(), "the marker is published");
    assert!(h.at(&json!({"handle": "primitive:rotate"})).is_err(), "a primitive has no ring");
    h.step(&json!({"drag": [{"handle": "primitive:position"}, {"world": to}], "steps": 12})).unwrap();
    h.settle();
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
}

fn drag_ok(h: &mut Harness, to: [f64; 3]) {
    drag(h, to);
    ok(h);
}

fn value(h: &Harness, e: &str) -> f64 {
    h.app.session.doc.eval(e, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

fn point(h: &Harness, p: &solidcraft_engine::doc::PointExpr) -> Vec3 {
    Vec3::new(value(h, &p[0]), value(h, &p[1]), value(h, &p[2]))
}

/// The open dialog's typed placement under `key` (the corner or centre fields), in mm.
fn typed(h: &Harness, key: &str) -> Vec3 {
    let v = h.app.dialog.as_ref().and_then(|d| d.extra.get(key)).and_then(|v| v.as_array()).expect("typed fields");
    let c = |i: usize| value(h, v[i].as_str().expect("a typed field"));
    Vec3::new(c(0), c(1), c(2))
}

/// The last feature: the primitive just made.
fn last(h: &Harness) -> (String, FeatureKind) {
    let f = h.app.session.doc.features.last().expect("a feature");
    (f.name.clone(), f.kind.clone())
}

/// Edit Feature on `name` again: the marker stands on screen where `world` is.
fn reopened_at(h: &mut Harness, name: &str, world: [f64; 3]) {
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let at = h.at(&json!({"handle": "primitive:position"})).expect("the marker is published again");
    let expect = h.at(&json!({"world": world})).unwrap();
    assert!((at[0] - expect[0]).det_hypot(at[1] - expect[1]) < 2.0, "the edit opens with the marker where it was moved: {at:?} {expect:?}");
}

#[test]
fn marker_stands_a_new_box_on_the_face_through_its_corner_fields() {
    let mut h = plate();
    start(&mut h, "solid.box");
    drag(&mut h, [40.0, 25.0, 10.0]);
    let d = h.app.dialog.as_ref().expect("the dialog is open");
    assert!(matches!(d.kind, Kind::Primitive { at: None, .. }), "the typed placement stays: the fields show it");
    assert!(typed(&h, "corner").dist(Vec3::new(30.0, 15.0, 10.0)) < 1e-3, "the corner fields took the drop: {:?}", d.extra.get("corner"));
    ok(&mut h);
    let (name, kind) = last(&h);
    let FeatureKind::Box { corner, .. } = &kind else { panic!("a Box: {kind:?}") };
    // 20 × 20 × 20 by default, centred over the drop and standing on the top.
    assert!(point(&h, corner).dist(Vec3::new(30.0, 15.0, 10.0)) < 1e-3, "the corner: {:?}", point(&h, corner));
    reopened_at(&mut h, &name, [40.0, 25.0, 10.0]);
}

/// Sizes that are expressions stay expressions in the dropped corner, as a pre-selected face's
/// box keeps them (`box_corner`), so the box stays centred on the drop when a parameter they
/// name changes.
#[test]
fn a_dropped_box_keeps_its_size_expressions_so_it_stays_centred_when_they_change() {
    let mut h = plate();
    h.app.run("parameters.add", json!({"name": "side", "expression": "20 mm"})).unwrap();
    start(&mut h, "solid.box");
    if let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind)
        && let Some(f) = fields.iter_mut().find(|f| f.0 == "length")
    {
        f.1 = "side".into();
    }
    assert!(drop_on(&mut h, [40.0, 25.0, 10.0]));
    assert!(typed(&h, "corner").dist(Vec3::new(30.0, 15.0, 10.0)) < 1e-3, "{:?}", typed(&h, "corner"));
    ok(&mut h);
    h.app.run("parameters.change", json!({"name": "side", "expression": "40 mm"})).unwrap();
    h.settle();
    let (_, kind) = last(&h);
    let FeatureKind::Box { corner, .. } = &kind else { panic!("a Box: {kind:?}") };
    assert!((point(&h, corner).x - 20.0).abs() < 1e-3, "still centred on x = 40: {corner:?}");
}

#[test]
fn marker_moves_a_box_placed_by_its_centre_through_its_centre_fields() {
    let mut h = plate();
    let made = h.app.run("solid.box", json!({"length": 10, "width": 6, "height": 8, "center": [20, 15, 14], "operation": "join"})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    // Edit Feature reads the stored centre back with Center chosen (#14487).
    let at = h.at(&json!({"handle": "primitive:position"})).unwrap();
    let expect = h.at(&json!({"world": [20, 15, 10]})).unwrap();
    assert!((at[0] - expect[0]).det_hypot(at[1] - expect[1]) < 2.0, "the marker stands under the centre, on the bottom: {at:?} {expect:?}");
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.extra.contains_key("center") && !d.extra.contains_key("corner")));
    drag(&mut h, [60.0, 35.0, 10.0]);
    let d = h.app.dialog.as_ref().expect("the dialog is open");
    assert!(typed(&h, "center").dist(Vec3::new(60.0, 35.0, 14.0)) < 1e-3, "the centre fields took the drop: {:?}", d.extra.get("center"));
    ok(&mut h);
    let f = h.app.session.doc.find_feature(&name).expect("the Box is still there");
    let FeatureKind::Box { corner, centred, .. } = &f.kind else { panic!("a Box: {:?}", f.kind) };
    assert!(*centred, "still placed by its centre");
    assert!(point(&h, corner).dist(Vec3::new(60.0, 35.0, 14.0)) < 1e-3, "moved: {:?}", point(&h, corner));
    reopened_at(&mut h, &name, [60.0, 35.0, 10.0]);
}

#[test]
fn a_dropped_box_stands_out_from_a_side_face_and_under_the_underside() {
    let s = solidcraft_engine_app::session();
    let mut extra = serde_json::Map::new();
    let size = Vec3::new(20.0, 10.0, 6.0);
    let written = crate::primitive_placement::dropped(&s, "solid.box", &mut extra, Vec3::new(80.0, 25.0, 5.0), Vec3::X, size, [""; 3]);
    assert_eq!(written, Some(json!(["80 mm", "20 mm", "2 mm"])), "out from the +X side, centred across it");
    assert_eq!(extra.get("corner"), written.as_ref());
    extra.remove("corner");
    extra.insert("center".into(), json!(["0", "0", "0"]));
    let written = crate::primitive_placement::dropped(&s, "solid.box", &mut extra, Vec3::new(40.0, 25.0, 0.0), -Vec3::Z, size, [""; 3]);
    assert_eq!(written, Some(json!(["40 mm", "25 mm", "-3 mm"])), "below the underside: the centre half the height down");
    assert!(!extra.contains_key("corner"), "the choice of Center stays");
}

/// In a metre design a drop writes the Box's fields in metres, as a picked point does, and what
/// they say is the dropped place to the micrometre: no millimetre lost to the field's unit.
#[test]
fn a_dropped_box_in_a_metre_design_is_written_in_metres_at_the_dropped_place() {
    let mut s = solidcraft_engine_app::session();
    s.execute("document.units", &json!({"units": "m"})).unwrap();
    let mut extra = serde_json::Map::new();
    let written = crate::primitive_placement::dropped(
        &s,
        "solid.box",
        &mut extra,
        Vec3::new(80.0123, 25.4567, 5.0),
        Vec3::Z,
        Vec3::new(20.0, 10.0, 6.0),
        [""; 3],
    );
    assert_eq!(written, Some(json!(["0.070012 m", "0.020457 m", "0.005 m"])), "centred across the top face, in metres");
    let Some(serde_json::Value::Array(corner)) = extra.get("corner") else { panic!("the corner: {extra:?}") };
    let at: Vec<f64> = corner.iter().map(|c| s.doc.eval(c.as_str().unwrap(), solidcraft_engine::doc::expr::Kind::Length).unwrap()).collect();
    for (got, want) in at.iter().zip([70.012, 20.457, 5.0]) {
        assert!((got - want).abs() < 1e-6, "{at:?}");
    }
}

/// A bare size ("2") is in the design's unit for the marker, as OK reads it: in an inch design a
/// 2 in long box dropped at x = 40 mm starts 1 in before it, and its outline is 2 in long.
#[test]
fn a_bare_size_is_read_in_the_design_unit_by_the_marker() {
    let mut h = plate();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.settle();
    start(&mut h, "solid.box");
    if let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind)
        && let Some(f) = fields.iter_mut().find(|f| f.0 == "length")
    {
        f.1 = "2".into();
    }
    let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
    assert!((size.x - 50.8).abs() < 1e-6, "2 in: {size:?}");
    assert!(drop_on(&mut h, [40.0, 25.0, 10.0]));
    assert!((typed(&h, "corner").x - (40.0 - 25.4)).abs() < 1e-3, "{:?}", typed(&h, "corner"));
    // A decimal comma and a unitless expression are in the design's unit too, as OK reads them.
    for (text, inches) in [("2,5", 2.5), ("2 * 1", 2.0)] {
        if let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && let Some(f) = fields.iter_mut().find(|f| f.0 == "length")
        {
            f.1 = text.into();
        }
        let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
        assert!((size.x - inches * 25.4).abs() < 1e-6, "{text}: {size:?}");
    }
}

/// An empty placement field is 0, as OK sends it: while one is cleared to be retyped the marker
/// stays where the other two put it, for the Centre and the Corner alike.
#[test]
fn an_empty_placement_field_counts_as_zero_for_the_marker() {
    let mut h = plate();
    start(&mut h, "solid.box");
    let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("center".into(), json!(["", "100", "200"]));
    let (base, _) = place(&h);
    assert!(base.dist(Vec3::new(0.0, 100.0, 200.0 - size.z / 2.0)) < 1e-6, "centre with x empty: {base:?}");
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.remove("center");
    d.extra.insert("corner".into(), json!(["300", "", "400"]));
    let (base, _) = place(&h);
    assert!(base.dist(Vec3::new(300.0 + size.x / 2.0, size.y / 2.0, 400.0)) < 1e-6, "corner with y empty: {base:?}");
}

/// A typed corner is read as the size fields read it, by the marker and by OK alike: in an inch
/// design a decimal comma, a unitless expression, a value with its unit and a bare number are all
/// inches, and the marker stands over the corner of the box OK makes.
#[test]
fn a_typed_corner_is_in_the_design_unit_for_the_marker_and_for_ok() {
    for (text, inches) in [("1,5", 1.5), ("2 * 1", 2.0), ("1,5 in", 1.5), ("3", 3.0)] {
        let mut h = Harness::new();
        h.app.preferences.placement_handles = true;
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.settle();
        start(&mut h, "solid.box");
        let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
        h.app.dialog.as_mut().unwrap().extra.insert("corner".into(), json!([text, text, text]));
        let (base, _) = place(&h);
        let marked = base - Vec3::new(size.x / 2.0, size.y / 2.0, 0.0);
        ok(&mut h);
        let r = h.app.session.execute("inspect.measure", &json!({})).unwrap();
        let min = &r["bodies"][0]["bbox"]["min"];
        let made = Vec3::new(min[0].as_f64().unwrap(), min[1].as_f64().unwrap(), min[2].as_f64().unwrap());
        let want = Vec3::new(inches, inches, inches) * 25.4;
        assert!(marked.dist(want) < 1e-6, "{text}: the marker's corner {marked:?}, want {want:?}");
        assert!(made.dist(want) < 1e-6, "{text}: OK's corner {made:?}, want {want:?}");
    }
}

/// A size typed as a bare expression ("2 * 1") is in the design's unit, as OK reads it: in an
/// inch design the corner a drop writes is 1 in back from the point, not 1 mm.
#[test]
fn a_dropped_box_reads_a_bare_size_expression_in_the_design_unit() {
    let mut s = solidcraft_engine_app::session();
    s.execute("document.units", &json!({"units": "in"})).unwrap();
    let mut extra = serde_json::Map::new();
    crate::primitive_placement::dropped(
        &s,
        "solid.box",
        &mut extra,
        Vec3::new(50.8, 50.8, 0.0),
        Vec3::Z,
        Vec3::new(50.8, 50.8, 25.4),
        ["2 * 1", "2 * 1", "1"],
    );
    let Some(serde_json::Value::Array(corner)) = extra.get("corner") else { panic!("the corner: {extra:?}") };
    let x = s.doc.eval(corner[0].as_str().unwrap(), solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((x - 25.4).abs() < 1e-6, "1 in back from 2 in: {x} mm from {corner:?}");
}

#[test]
fn marker_stands_a_new_cylinder_on_the_face_through_its_face_input() {
    let mut h = plate();
    start(&mut h, "solid.cylinder");
    // Nothing was pre-selected: the marker starts where the command would put it, the origin.
    drag(&mut h, [40.0, 25.0, 10.0]);
    let d = h.app.dialog.as_ref().expect("the dialog is still open");
    match d.inputs[0].items.as_slice() {
        [Sel::Face { point, .. }] => assert!(point.dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5, "the Face input: {point:?}"),
        other => panic!("one face place in the Face input, not {other:?}"),
    }
    let Kind::Primitive { at, .. } = &d.kind else { panic!("a primitive") };
    assert!(at.is_some_and(|(p, n)| p.dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5 && n == Some(Vec3::Z)), "it stands where the input is: {at:?}");
    ok(&mut h);
    let (name, kind) = last(&h);
    let FeatureKind::Cylinder { base, axis, .. } = &kind else { panic!("a Cylinder: {kind:?}") };
    assert!(point(&h, base).dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5, "stands where it was dropped: {:?}", point(&h, base));
    let axis = solidcraft_engine::doc::literal_dir(axis);
    assert!(axis.is_some_and(|a| a.dist(Vec3::Z) < 1e-9), "along the face normal: {axis:?}");
    reopened_at(&mut h, &name, [40.0, 25.0, 10.0]);
}

#[test]
fn dragging_a_cylinder_with_a_reference_edge_keeps_its_typed_distance() {
    let mut h = plate();
    start(&mut h, "solid.cylinder");
    h.step(&json!({"click": {"world": [30, 25, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"click": {"world": [0, 20, 10]}})).unwrap();
    h.settle();
    let distance = |h: &Harness| match &h.app.dialog.as_ref().expect("a dialog").kind {
        Kind::Primitive { refs, .. } => value(h, &refs.distance[0]),
        other => panic!("a primitive: {other:?}"),
    };
    assert!((distance(&h) - 30.0).abs() < 0.5, "measured from the left edge: {}", distance(&h));
    // The left edge holds it at x = 30, as it holds a hole: the drag moves it along the edge only.
    drag(&mut h, [50.0, 30.0, 10.0]);
    assert!((distance(&h) - 30.0).abs() < 0.5, "the typed distance stays: {}", distance(&h));
    ok(&mut h);
    let (_, kind) = last(&h);
    let FeatureKind::Cylinder { base, references, .. } = &kind else { panic!("a Cylinder: {kind:?}") };
    assert_eq!(references.len(), 1);
    let b = point(&h, base);
    assert!((b.x - 30.0).abs() < 0.5 && (b.y - 30.0).abs() < 0.5, "along the edge to y = 30: {b:?}");
}

#[test]
fn a_cylinder_held_by_one_edge_keeps_its_typed_distance_when_its_face_is_picked_again() {
    let mut h = plate();
    start(&mut h, "solid.cylinder");
    h.step(&json!({"click": {"world": [30, 25, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"click": {"world": [0, 20, 10]}})).unwrap();
    h.settle();
    let distance = |h: &Harness| match &h.app.dialog.as_ref().expect("a dialog").kind {
        Kind::Primitive { refs, .. } => value(h, &refs.distance[0]),
        other => panic!("a primitive: {other:?}"),
    };
    assert!((distance(&h) - 30.0).abs() < 0.5, "measured from the left edge: {}", distance(&h));
    // A pick elsewhere on the face, as a drag of the marker does, moves it along the edge only.
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    h.step(&json!({"click": {"world": [50, 35, 10]}})).unwrap();
    h.settle();
    assert!((distance(&h) - 30.0).abs() < 0.5, "the typed distance stays: {}", distance(&h));
    let at = match &h.app.dialog.as_ref().expect("a dialog").kind {
        Kind::Primitive { at: Some((p, _)), .. } => *p,
        other => panic!("a placed cylinder: {other:?}"),
    };
    assert!((at.x - 30.0).abs() < 0.5 && (at.y - 35.0).abs() < 0.5, "along the edge to y = 35: {at:?}");
    // A pick on another face of the plate is the dialog's, as with the handles off: it moves there.
    let top = match h.app.dialog.as_ref().and_then(|d| d.inputs[0].items.first()) {
        Some(Sel::Face { index, .. }) => *index,
        other => panic!("a face pick: {other:?}"),
    };
    h.step(&json!({"click": {"handle": "dialog:Face"}})).unwrap();
    assert!(drop_on_pick(&mut h, [80.0, 25.0, 5.0]), "the side face is picked");
    match h.app.dialog.as_ref().and_then(|d| d.inputs[0].items.first()) {
        Some(Sel::Face { index, point, .. }) => assert!(*index != top && (point.x - 80.0).abs() < 1e-6, "on the side face: {index} {point:?}"),
        other => panic!("a face pick: {other:?}"),
    }
}

/// The open dialog takes a viewport pick of the face at `p`, the shared handles first, as a click does.
fn drop_on_pick(h: &mut Harness, p: [f64; 3]) -> bool {
    let Some(sel) = crate::dialogs::face_sel(&h.app.session, Vec3::new(p[0], p[1], p[2])) else { return false };
    let mut d = h.app.dialog.take().expect("a dialog");
    if !crate::place_gizmo::pick_held(&h.app, &mut d, &sel) {
        d.pick(&h.app.session, sel);
    }
    h.app.dialog = Some(d);
    h.settle();
    true
}

#[test]
fn marker_stands_a_new_cone_on_the_face() {
    let mut h = plate();
    start(&mut h, "solid.cone");
    drag_ok(&mut h, [40.0, 25.0, 10.0]);
    let (name, kind) = last(&h);
    let FeatureKind::Cone { base, axis, .. } = &kind else { panic!("a Cone: {kind:?}") };
    assert!(point(&h, base).dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5, "{:?}", point(&h, base));
    assert!(solidcraft_engine::doc::literal_dir(axis).is_some_and(|a| a.dist(Vec3::Z) < 1e-9), "{axis:?}");
    reopened_at(&mut h, &name, [40.0, 25.0, 10.0]);
}

#[test]
fn marker_moves_a_sphere_from_edit_feature() {
    let mut h = plate();
    let made = h.app.run("solid.sphere", json!({"radius": 4, "center": [15, 15, 10], "operation": "join"})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    reopened_at(&mut h, &name, [15.0, 15.0, 10.0]);
    drag_ok(&mut h, [60.0, 35.0, 10.0]);
    let f = h.app.session.doc.find_feature(&name).expect("the Sphere is still there");
    let FeatureKind::Sphere { center, .. } = &f.kind else { panic!("a Sphere: {:?}", f.kind) };
    assert!(point(&h, center).dist(Vec3::new(60.0, 35.0, 10.0)) < 0.5, "moved: {:?}", point(&h, center));
    h.step(&json!({"expect": {"errors": 0, "bodies": 1}})).unwrap();
    reopened_at(&mut h, &name, [60.0, 35.0, 10.0]);
}

#[test]
fn marker_stands_a_new_torus_on_the_face() {
    let mut h = plate();
    start(&mut h, "solid.torus");
    // Off the plate's middle: there the torus (25 mm out) touches both long sides, and a drop a
    // micrometre off it is a near-tangent join the kernel refuses.
    drag_ok(&mut h, [40.0, 20.0, 10.0]);
    let (name, kind) = last(&h);
    let FeatureKind::Torus { center, .. } = &kind else { panic!("a Torus: {kind:?}") };
    assert!(point(&h, center).dist(Vec3::new(40.0, 20.0, 10.0)) < 0.5, "{:?}", point(&h, center));
    reopened_at(&mut h, &name, [40.0, 20.0, 10.0]);
}

#[test]
fn coil_marker_follows_the_typed_axis_instead_of_the_placement_face() {
    let mut h = plate();
    start(&mut h, "solid.coil");
    let d = h.app.dialog.as_mut().unwrap();
    if let Kind::Primitive { at, .. } = &mut d.kind {
        *at = Some((Vec3::ZERO, Some(Vec3::Z)));
    }
    for (value, expected) in [(json!("X"), Vec3::X), (json!("Y"), Vec3::Y), (json!([1, 1, 0]), Vec3::new(1.0, 1.0, 0.0).normalized().unwrap())] {
        h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), value);
        let (_, direction) = frame(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(direction.dist(expected) < 1e-9);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let sent: solidcraft_engine::schema::AxisDir = serde_json::from_value(commands[0].1["axis"].clone()).unwrap();
        assert!(sent.0.dist(direction) < 1e-9);
    }
    assert!(drop_on(&mut h, [80.0, 25.0, 5.0]));
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!d.extra.contains_key("axis"), "placing on a new face resets the typed axis");
    assert!(frame(&h.app, d).unwrap().1.dist(Vec3::X) < 1e-9);
}

#[test]
fn coil_marker_follows_typed_axis_references() {
    let mut h = plate();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "axis": "Y", "base": [100, 0, 0], "body_name": "Shaft"})).unwrap();
    start(&mut h, "solid.coil");
    let d = h.app.dialog.as_mut().unwrap();
    if let Kind::Primitive { at, .. } = &mut d.kind {
        *at = Some((Vec3::new(20.0, 30.0, 10.0), Some(Vec3::Z)));
    }
    for (axis, base) in [
        (json!({"type":"world","axis":"Y"}), Vec3::ZERO),
        (json!({"dir":[0,2,0]}), Vec3::ZERO),
        (json!({"face":[105,3,0],"body":"Shaft"}), Vec3::new(100.0, 0.0, 0.0)),
    ] {
        h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), axis);
        assert_eq!(frame(&h.app, h.app.dialog.as_ref().unwrap()), Some((base, Vec3::Y)));
    }
    // An edit dialog gives back a picked edge as the placement's edge; the marker reads it too.
    let edge = h.app.session.model.state().body("Shaft").and_then(|body| {
        let names = solidcraft_engine::doc::naming::edge_names(body);
        names.into_iter().find_map(|name| {
            solidcraft_engine::doc::construct::named_edge_pick(&h.app.session.model.state(), Vec3::new(105.0, 0.0, 0.0), &name)
                .filter(|(_, _, point)| point.dist(Vec3::new(105.0, 0.0, 0.0)) < 1e-6)
                .map(|_| name)
        })
    });
    let edge = edge.expect("the Shaft's end circle has a name");
    let axis = json!({"type":"placed_edge","body":"Shaft","path":[],"at":[105,0,0],"name":edge});
    h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), axis);
    let (base, direction) = frame(&h.app, h.app.dialog.as_ref().unwrap()).expect("a marker");
    assert!(base.dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-6 && direction.dist(Vec3::Y) < 1e-9, "{base:?} {direction:?}");
}

#[test]
fn marker_stands_a_new_coil_on_the_face() {
    let mut h = plate();
    start(&mut h, "solid.coil");
    drag_ok(&mut h, [40.0, 25.0, 10.0]);
    let (name, kind) = last(&h);
    let FeatureKind::Coil { base, axis, .. } = &kind else { panic!("a Coil: {kind:?}") };
    assert!(point(&h, base).dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5, "{:?}", point(&h, base));
    assert!(solidcraft_engine::doc::literal_dir(axis).is_some_and(|a| a.dist(Vec3::Z) < 1e-9), "{axis:?}");
    reopened_at(&mut h, &name, [40.0, 25.0, 10.0]);
}

#[test]
fn a_coil_with_a_sketch_profile_has_no_marker() {
    let mut h = plate();
    // A circle on the plate's top: a profile the Coil can sweep.
    let sketch = h.app.run("sketch.create", json!({"plane": {"face": [40, 25, 10]}})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [60, 25], "radius": 3})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    start(&mut h, "solid.coil");
    assert!(h.at(&json!({"handle": "primitive:position"})).is_ok(), "a coil of its own section has the marker");
    h.app.dialog.as_mut().expect("a dialog").inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.frames(2);
    assert!(h.at(&json!({"handle": "primitive:position"})).is_err(), "with a profile picked, no marker");
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sketch"], json!(sketch), "the coil is made from the profile: {:?}", commands[0].1);
}

/// With the preference off (the default) no primitive's dialog shows the marker.
#[test]
fn with_the_preference_off_no_primitive_has_a_marker() {
    let mut h = plate();
    h.app.preferences.placement_handles = false;
    for cmd in ["solid.box", "solid.cone", "solid.wedge", "solid.coil", "solid.cylinder", "solid.sphere", "solid.torus"] {
        start(&mut h, cmd);
        assert!(h.app.dialog.is_some(), "{cmd}: a dialog");
        assert!(h.at(&json!({"handle": "primitive:position"})).is_err(), "{cmd}: no marker is published");
        h.app.dialog = None;
    }
}

/// The open dialog's marker place and the direction the solid grows from it.
fn place(h: &Harness) -> (Vec3, Vec3) {
    frame(&h.app, h.app.dialog.as_ref().expect("a dialog")).expect("a place")
}

/// The open dialog's footprint at its marker.
fn outline(h: &Harness) -> Vec<Vec3> {
    let (base, n) = place(h);
    footprint(&h.app, h.app.dialog.as_ref().expect("a dialog"), base, n)
}

/// The marker dropped on the face at `p`, as one frame of a drag does; whether it took it. The
/// frame after is not run, so the place read next is the one the drop itself left.
fn drop_on(h: &mut Harness, p: [f64; 3]) -> bool {
    let Some(Sel::Face { body, index, point }) = crate::dialogs::face_sel(&h.app.session, Vec3::new(p[0], p[1], p[2])) else {
        panic!("a face at {p:?}")
    };
    let mut d = h.app.dialog.take().expect("a dialog");
    let took = move_to(&h.app, &mut d, &[Hit::Face { body, index, point }], 0);
    h.app.dialog = Some(d);
    took
}

#[test]
fn a_box_dropped_on_a_side_face_stands_on_it_and_reopens_there() {
    let mut h = plate();
    start(&mut h, "solid.box");
    assert!(drop_on(&mut h, [80.0, 25.0, 5.0]), "the side face takes the box");
    let (base, n) = place(&h);
    assert!(base.dist(Vec3::new(80.0, 25.0, 5.0)) < 1e-3 && n.dist(Vec3::X) < 1e-9, "on the side face: {base:?} {n:?}");
    assert!(outline(&h).iter().all(|p| (p.x - 80.0).abs() < 1e-6), "the outline lies on the side face: {:?}", outline(&h));
    ok(&mut h);
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let (base, n) = place(&h);
    assert!(base.dist(Vec3::new(80.0, 25.0, 5.0)) < 1e-3 && n.dist(Vec3::X) < 1e-9, "reopened on the side face: {base:?} {n:?}");
}

#[test]
fn a_side_drop_does_not_follow_another_box_with_the_same_fields() {
    let mut h = plate();
    start(&mut h, "solid.box");
    assert!(drop_on(&mut h, [80.0, 25.0, 5.0]));
    let typed = h.app.dialog.as_ref().unwrap().extra.get("corner").cloned().expect("the corner fields");
    // Another design with no plate: the same fields stand the box on nothing, so its marker is
    // under it.
    let mut other = Harness::new();
    other.app.preferences.placement_handles = true;
    start(&mut other, "solid.box");
    other.app.dialog.as_mut().unwrap().extra.insert("corner".into(), typed);
    let (base, n) = place(&other);
    assert!(n.dist(Vec3::Z) < 1e-9 && base.dist(Vec3::new(90.0, 25.0, -5.0)) < 1e-3, "the middle of its bottom: {base:?} {n:?}");
}

#[test]
fn a_typed_box_beside_a_far_face_in_the_same_plane_does_not_stand_on_it() {
    let mut h = plate();
    start(&mut h, "solid.box");
    // The box's left side is in the plane of the plate's right side (x = 80), 150 mm away from it.
    let fields = json!(["80", "200", "0"]);
    h.app.dialog.as_mut().unwrap().extra.insert("corner".into(), fields);
    let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
    let (base, n) = place(&h);
    let bottom = Vec3::new(80.0 + size.x / 2.0, 200.0 + size.y / 2.0, 0.0);
    assert!(n.dist(Vec3::Z) < 1e-9 && base.dist(bottom) < 1e-6, "the middle of its bottom, not the far face's side: {base:?} {n:?}");
}

#[test]
fn a_typed_box_dropped_on_a_round_wall_stands_out_from_it() {
    let mut h = plate();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [40, 25, 10], "operation": "new"})).unwrap();
    h.settle();
    start(&mut h, "solid.box");
    let size = h.app.dialog.as_ref().map(|d| super::box_size(&h.app, d)).unwrap();
    assert!(drop_on(&mut h, [50.0, 25.0, 20.0]), "the wall takes the box");
    let corner = typed(&h, "corner");
    assert!(
        (corner.x - 50.0).abs() < 1e-3 && (corner.z - (20.0 - size.z / 2.0)).abs() < 1e-3,
        "out from the wall along +X, centred on the point: {corner:?}"
    );
    // Off the world axes the wall's way out is tilted: a typed box, square to the world, does not
    // take it (as a tilted face does not), rather than stand buried on +Z at the point.
    let before = typed(&h, "corner");
    let a = std::f64::consts::FRAC_PI_4;
    assert!(!drop_on(&mut h, [40.0 + 10.0 * a.det_cos(), 25.0 + 10.0 * a.det_sin(), 20.0]), "45 degrees round the wall does not take it");
    assert!(typed(&h, "corner").dist(before) < 1e-9, "the box stays where it was: {:?}", typed(&h, "corner"));
}

#[test]
fn a_typed_box_is_not_dropped_on_a_tilted_face() {
    let mut h = plate();
    h.app.run("solid.chamfer", json!({"edges": [[80, 25, 10]], "distance": 5})).unwrap();
    h.settle();
    start(&mut h, "solid.box");
    let before = h.app.dialog.as_ref().unwrap().extra.clone();
    assert!(!drop_on(&mut h, [77.5, 25.0, 7.5]), "a tilted face has no outline to stand the box on");
    assert_eq!(h.app.dialog.as_ref().unwrap().extra, before, "the fields are left alone");
}

#[test]
fn a_cylinder_dropped_on_another_body_lets_go_of_the_edges_it_cannot_reach() {
    let mut h = plate();
    h.app.run("solid.box", json!({"length": 40, "width": 50, "height": 10, "corner": [120, 0, 0], "operation": "new"})).unwrap();
    h.settle();
    start(&mut h, "solid.cylinder");
    h.step(&json!({"click": {"world": [30, 25, 10]}})).unwrap();
    h.settle();
    h.step(&json!({"click": {"world": [0, 20, 10]}})).unwrap();
    h.settle();
    drag_ok(&mut h, [140.0, 25.0, 10.0]);
    let (_, kind) = last(&h);
    let FeatureKind::Cylinder { base, references, .. } = &kind else { panic!("a Cylinder: {kind:?}") };
    assert!(references.is_empty(), "the plate's edge is let go: {references:?}");
    assert!(point(&h, base).dist(Vec3::new(140.0, 25.0, 10.0)) < 0.5, "{:?}", point(&h, base));
}

#[test]
fn a_box_on_a_vertex_has_its_marker_and_outline_at_its_bottom() {
    let mut h = plate();
    h.app.session.selection = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::new(80.0, 50.0, 10.0) }];
    start(&mut h, "solid.box");
    // The box is centred on the vertex (20 high), so its bottom is 10 below it.
    let (base, n) = place(&h);
    assert!(base.dist(Vec3::new(80.0, 50.0, 0.0)) < 1e-6 && n.dist(Vec3::Z) < 1e-9, "{base:?} {n:?}");
    assert!(outline(&h).iter().all(|p| p.z.abs() < 1e-6), "the outline is the box's bottom: {:?}", outline(&h));
}

#[test]
fn a_box_sphere_or_torus_moved_by_its_marker_drops_its_point_pick() {
    for cmd in ["solid.box", "solid.sphere", "solid.torus"] {
        let mut h = plate();
        start(&mut h, cmd);
        {
            let s = &h.app.session;
            let d = h.app.dialog.as_mut().unwrap();
            d.pick(s, Sel::Vertex { body: "Body1".into(), point: Vec3::new(0.0, 0.0, 10.0) });
        }
        assert!(!h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "{cmd}: the point is picked");
        assert!(drop_on(&mut h, [40.0, 25.0, 10.0]));
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs[0].items.is_empty(), "{cmd}: the pick no longer says where it is: {:?}", d.inputs[0].items);
        assert!(crate::canvas::anchor(&h.app, d).is_none(), "{cmd}: nothing on the canvas stays at the old point");
    }
}

#[test]
fn a_torus_dropped_on_a_side_face_is_outlined_flat_as_it_is_made() {
    let mut h = plate();
    start(&mut h, "solid.torus");
    assert!(drop_on(&mut h, [80.0, 25.0, 5.0]));
    let o = outline(&h);
    assert!(!o.is_empty() && o.iter().all(|p| (p.z - 5.0).abs() < 1e-6), "flat about its centre: {o:?}");
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1.get("axis").is_none(), "the torus has no axis to tilt: {:?}", commands[0].1);
}

#[test]
fn a_cylinder_follows_its_marker_in_the_same_frame() {
    let mut h = plate();
    start(&mut h, "solid.cylinder");
    assert!(drop_on(&mut h, [40.0, 25.0, 10.0]));
    let (base, n) = place(&h);
    assert!(base.dist(Vec3::new(40.0, 25.0, 10.0)) < 0.5 && n.dist(Vec3::Z) < 1e-9, "no frame behind the pointer: {base:?}");
}

#[test]
fn a_cone_coil_or_cylinder_is_not_dropped_on_a_curved_face() {
    let mut h = plate();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [40, 25, 10], "operation": "new"})).unwrap();
    h.settle();
    for cmd in ["solid.cone", "solid.coil", "solid.cylinder"] {
        start(&mut h, cmd);
        let before = place(&h);
        assert!(!drop_on(&mut h, [50.0, 25.0, 20.0]), "{cmd}: a curved face has no one axis to stand on");
        assert_eq!(place(&h), before, "{cmd}: it stays where it was");
        h.app.dialog = None;
    }
}

#[test]
fn a_tilted_cone_placed_at_a_point_keeps_its_axis_for_the_marker() {
    let mut h = plate();
    let made = h
        .app
        .run("solid.cone", json!({"radius": 5, "top_radius": 0, "height": 10, "base": [20, 20, 30], "axis": [1, 0, 0], "operation": "new"}))
        .unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    if let Some(Kind::Primitive { at, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *at = Some((Vec3::new(20.0, 20.0, 30.0), None));
    }
    let (_, n) = place(&h);
    assert!(n.dist(Vec3::X) < 1e-9, "the axis the cone is made along: {n:?}");
    assert!(outline(&h).iter().all(|p| (p.x - 20.0).abs() < 1e-6), "the base circle across that axis");
}

#[test]
fn a_cylinder_with_a_reference_edge_reopens_with_its_marker_and_outline_on_its_face() {
    let mut h = plate();
    let made = h
        .app
        .run("solid.cylinder", json!({"radius": 4, "height": 8, "base": [30, 25, 10], "axis": [0, 0, 1], "references": [{"edge": [0, 20, 10], "distance": "30 mm"}], "operation": "join"}))
        .unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    reopened_at(&mut h, &name, [30.0, 25.0, 10.0]);
    let o = outline(&h);
    assert!(!o.is_empty() && o.iter().all(|p| (p.z - 10.0).abs() < 1e-6 && (p.dist(Vec3::new(30.0, 25.0, 10.0)) - 4.0).abs() < 1e-6), "{o:?}");
}

/// Editing a cylinder whose axis holds expressions (#18822) and pressing OK keeps the axis as
/// expressions and keeps its reference edges, whether the axis stands square to the face it is
/// on now or not; a tilted cylinder away from any face keeps its axis too.
#[test]
fn editing_a_cylinder_with_an_expression_axis_keeps_its_axis_and_reference_edges() {
    for tilt in ["0 deg", "20 deg"] {
        let mut h = plate();
        h.app.run("parameters.add", json!({"name": "t", "expression": tilt})).unwrap();
        let made = h
            .app
            .run(
                "solid.cylinder",
                json!({"radius": 4, "height": 8, "base": [30, 25, 10], "axis": ["0", "sin(t)", "cos(t)"],
                       "references": [{"edge": [0, 20, 10], "distance": "30 mm"}], "operation": "join"}),
            )
            .unwrap();
        let name = made["name"].as_str().unwrap().to_string();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.settle();
        ok(&mut h);
        let (_, kind) = last(&h);
        let FeatureKind::Cylinder { axis, references, .. } = &kind else { panic!("a Cylinder: {kind:?}") };
        assert_eq!(axis.clone().map(|e| e.to_string()), ["0", "sin(t)", "cos(t)"], "{tilt}: the axis stays expressions");
        assert_eq!(references.len(), 1, "{tilt}: the reference edge stays: {references:?}");
        assert_eq!(references[0].distance.to_string(), "30 mm", "{tilt}");
    }
    // Away from any face, tilted by its expressions.
    let mut h = plate();
    h.app.run("parameters.add", json!({"name": "t", "expression": "30 deg"})).unwrap();
    let made = h
        .app
        .run("solid.cylinder", json!({"radius": 2, "height": 5, "base": [100, 100, 50], "axis": ["sin(t)", 0, "cos(t)"], "operation": "new"}))
        .unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    ok(&mut h);
    let (_, kind) = last(&h);
    let FeatureKind::Cylinder { axis, .. } = &kind else { panic!("a Cylinder: {kind:?}") };
    assert_eq!(axis.clone().map(|e| e.to_string()), ["sin(t)", "0", "cos(t)"], "the floating cylinder keeps its axis");
}

/// A cylinder tilted off its face by its axis expressions (#18822), whose reference edge has
/// moved since it was made, still edits: OK finds the edge by its name where it is now, rather
/// than refusing because nothing is left at the point it was picked at. It sends nothing the
/// command doesn't take, so it also passes a strict parameter check.
#[test]
fn editing_a_tilted_cylinder_follows_its_moved_reference_edge() {
    for strict in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "t", "expression": "20 deg"})).unwrap();
        h.app.run("parameters.add", json!({"name": "dx", "expression": "0 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": "80 mm + dx", "width": 50, "height": 10, "corner": ["-dx", 0, 0]})).unwrap();
        let made = h
            .app
            .run(
                "solid.cylinder",
                json!({"radius": 4, "height": 8, "base": [30, 25, 10], "axis": ["0", "sin(t)", "cos(t)"],
                       "references": [{"edge": [0, 20, 10], "distance": "30 mm"}], "operation": "join"}),
            )
            .unwrap();
        let name = made["name"].as_str().unwrap().to_string();
        h.app.run("parameters.change", json!({"name": "dx", "expression": "25 mm"})).unwrap();
        h.settle();
        if strict {
            h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        }
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.settle();
        // Its size arrows (#41195) stand where the edge puts it now, 30 mm from x = -25.
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("Edit Feature"), &|_, _| Some(Vec3::X));
        let height = sizes.iter().find(|s| s.key == "height").expect("the height");
        assert!(near(height.wall.base, [5.0, 25.0, 10.0], 1e-6), "strict {strict}: {:?}", height.wall);
        ok(&mut h);
        let f = h.app.session.doc.find_feature(&name).expect("the cylinder");
        let FeatureKind::Cylinder { axis, references, .. } = &f.kind else { panic!("a Cylinder: {:?}", f.kind) };
        assert_eq!(axis.clone().map(|e| e.to_string()), ["0", "sin(t)", "cos(t)"], "strict {strict}");
        assert_eq!(references.len(), 1, "strict {strict}: {references:?}");
        assert!((references[0].edge.0.x + 25.0).abs() < 1e-6, "strict {strict}: the edge where it is now: {:?}", references[0].edge);
        assert_eq!(references[0].distance.to_string(), "30 mm", "strict {strict}");
    }
}

// The size arrows (#41195): one on each wall a size of the open base shape moves.

/// An empty design with `cmd`'s window open, its `fields` typed, seen from above and the front
/// right, near enough for the arrows to snap to whole millimetres.
fn sized(cmd: &str, fields: &[(&str, &str)]) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    start(&mut h, cmd);
    for (key, text) in fields {
        set_size(&mut h, key, text);
    }
    h.settle();
    look(&mut h);
    h
}

fn look(h: &mut Harness) {
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.settle();
}

fn set_size(h: &mut Harness, key: &str, text: &str) {
    let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a primitive's window") };
    fields.iter_mut().find(|f| f.0 == key).unwrap_or_else(|| panic!("no field {key}")).1 = text.into();
}

fn size_text(h: &Harness, key: &str) -> String {
    if key == "coil_height" {
        return h.app.dialog.as_ref().and_then(|d| d.extra.get(key)?.as_str()).expect("a coil sized by its height").into();
    }
    let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("a primitive's window") };
    fields.iter().find(|f| f.0 == key).unwrap_or_else(|| panic!("no field {key}")).1.clone()
}

fn mm(h: &Harness, key: &str) -> f64 {
    value(h, &size_text(h, key))
}

/// The size arrows drawn in the last frame, by name.
fn arrows(h: &mut Harness) -> Vec<String> {
    let r = h.call("ui.handles", json!({"prefix": "size:"}));
    let mut names: Vec<String> =
        r["result"].as_array().into_iter().flatten().filter_map(|x| Some(x["name"].as_str()?.strip_prefix("size:")?.to_string())).collect();
    names.sort();
    names
}

/// The arrow `key` and the screen point that pulls its wall from `wall` to `to` (world points).
fn pull_points(h: &mut Harness, key: &str, wall: [f64; 3], to: [f64; 3]) -> ([f64; 2], [f64; 2]) {
    let tip = h.at(&json!({"handle": format!("size:{key}")})).unwrap_or_else(|e| panic!("the {key} arrow: {e}"));
    let window = h.app.viewport.dialog_rect.expect("the command's window");
    assert!(!window.contains(egui::pos2(tip[0] as f32, tip[1] as f32)), "the {key} arrow is under the window: {tip:?} {window:?}");
    let (from, to) = (h.at(&json!({"world": wall})).unwrap(), h.at(&json!({"world": to})).unwrap());
    (tip, [tip[0] + to[0] - from[0], tip[1] + to[1] - from[1]])
}

fn pull(h: &mut Harness, key: &str, wall: [f64; 3], to: [f64; 3]) {
    let (from, to) = pull_points(h, key, wall, to);
    h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
    h.settle();
}

fn pointer(h: &mut Harness, at: [f64; 2], press: Option<bool>) {
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if let Some(pressed) = press {
        events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.frame_with(events);
    h.frame();
}

fn escape(h: &mut Harness) {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![key(true)]);
    h.frame_with(vec![key(false)]);
}

/// The only body's volume and the corners of its bounds.
fn measured(h: &mut Harness) -> (f64, Vec3, Vec3) {
    let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.bodies.last().expect("a body").mesh().bounds();
    (volume, b.min, b.max)
}

fn near(a: Vec3, b: [f64; 3], tol: f64) -> bool {
    a.dist(Vec3::new(b[0], b[1], b[2])) < tol
}

#[test]
fn pulling_a_boxs_top_moves_the_top_alone_in_a_new_box_and_in_edit_feature() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    assert_eq!(arrows(&mut h), ["height", "length", "width"]);
    pull(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
    assert!((mm(&h, "height") - 30.0).abs() < 1e-9, "the field follows the top: {}", size_text(&h, "height"));
    assert_eq!((size_text(&h, "length").as_str(), size_text(&h, "width").as_str()), ("40", "30"));
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    assert!((volume - 36_000.0).abs() < 1e-3, "{volume}");
    assert!(near(low, [0.0; 3], 1e-6) && near(high, [40.0, 30.0, 30.0], 1e-6), "{low:?} {high:?}");
    // The same in Edit Feature, on the two side faces, as one step of Undo each time.
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let undo = h.app.session.undo.len();
    pull(&mut h, "length", [40.0, 15.0, 15.0], [50.0, 15.0, 15.0]);
    pull(&mut h, "width", [25.0, 30.0, 15.0], [25.0, 20.0, 15.0]);
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(near(low, [0.0; 3], 1e-6) && near(high, [50.0, 20.0, 30.0], 1e-6), "{low:?} {high:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

/// The wall stays under the pointer, so a diameter grows by twice the way and a radius by the way.
#[test]
fn pulling_a_cylinders_side_or_a_sphere_keeps_its_axis_or_centre() {
    let mut h = sized("solid.cylinder", &[("diameter", "20"), ("height", "30")]);
    assert_eq!(arrows(&mut h), ["diameter", "height"]);
    let right = h.app.cam.basis().0;
    let out = |r: f64, z: f64| [right.x * r, right.y * r, z];
    pull(&mut h, "diameter", out(10.0, 15.0), out(15.0, 15.0));
    assert!((mm(&h, "diameter") - 30.0).abs() < 1e-9, "{}", size_text(&h, "diameter"));
    pull(&mut h, "height", [0.0, 0.0, 30.0], [0.0, 0.0, 20.0]);
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(near(low, [-15.0, -15.0, 0.0], 0.05) && near(high, [15.0, 15.0, 20.0], 0.05), "{low:?} {high:?}");
    // Edit Feature shows a radius: the same way, half the number.
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    set_size_kind(&mut h, "radius", "15");
    assert_eq!(arrows(&mut h), ["height", "radius"]);
    pull(&mut h, "radius", out(15.0, 10.0), out(20.0, 10.0));
    assert!((mm(&h, "radius") - 20.0).abs() < 1e-9, "{}", size_text(&h, "radius"));

    let mut h = sized("solid.sphere", &[("diameter", "20")]);
    assert_eq!(arrows(&mut h), ["diameter"]);
    pull(&mut h, "diameter", out(10.0, 0.0), out(15.0, 0.0));
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(near(low, [-15.0; 3], 0.1) && near(high, [15.0; 3], 0.1), "{low:?} {high:?}");
}

/// The round size as a radius or a diameter, as the window's Size choice leaves it.
fn set_size_kind(h: &mut Harness, key: &'static str, text: &str) {
    let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a primitive's window") };
    let top = key.starts_with("top_");
    let round = |f: &str| f.ends_with("diameter") || f.ends_with("radius");
    *fields.iter_mut().find(|f| round(f.0) && f.0.starts_with("top_") == top).expect("a round size") = (key, text.into());
    h.settle();
}

/// The foot, the top edge and the top. A closed cone opens from its tip, and closes again.
#[test]
fn a_cones_foot_top_edge_and_height_are_pulled_and_its_axis_stays() {
    let mut h = sized("solid.cone", &[("diameter", "20"), ("top_diameter", "0"), ("height", "20")]);
    assert_eq!(arrows(&mut h), ["diameter", "height", "top_diameter"]);
    let right = h.app.cam.basis().0;
    let out = |r: f64, z: f64| [right.x * r, right.y * r, z];
    pull(&mut h, "top_diameter", out(0.0, 20.0), out(5.0, 20.0));
    assert_eq!([mm(&h, "diameter"), mm(&h, "top_diameter"), mm(&h, "height")], [20.0, 10.0, 20.0]);
    pull(&mut h, "diameter", out(10.0, 0.0), out(15.0, 0.0));
    pull(&mut h, "height", [0.0, 0.0, 20.0], [0.0, 0.0, 30.0]);
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    // A frustum of 15 and 5 mm radius, 30 mm high.
    let expected = std::f64::consts::PI * 30.0 / 3.0 * (225.0 + 75.0 + 25.0);
    assert!((volume - expected).abs() < 1e-3 * expected, "{volume} {expected}");
    assert!(near(low, [-15.0, -15.0, 0.0], 0.05) && near(high, [15.0, 15.0, 30.0], 0.05), "{low:?} {high:?}");
    // Edit Feature: closed to a point again, which the foot then may not be.
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let (foot, top) = if arrows(&mut h).contains(&"radius".to_string()) { ("radius", "top_radius") } else { ("diameter", "top_diameter") };
    pull(&mut h, top, out(5.0, 30.0), out(-20.0, 30.0));
    assert_eq!(mm(&h, top), 0.0);
    pull(&mut h, foot, out(15.0, 0.0), out(-20.0, 0.0));
    assert!(mm(&h, foot) > 0.0, "{}", size_text(&h, foot));
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(low.z.abs() < 1e-6 && (high.z - 30.0).abs() < 1e-6, "{low:?} {high:?}");
}

/// A cylinder or a cone of a height below zero hangs down from its base: its arrows are there, and
/// the height is pulled further down, never past the base.
#[test]
fn a_height_below_zero_is_pulled_down() {
    for (cmd, side) in [("solid.cylinder", "diameter"), ("solid.cone", "top_diameter")] {
        let mut h = sized(cmd, &[(side, "20"), ("height", "-20")]);
        let right = h.app.cam.basis().0;
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().unwrap(), &|_, _| Some(right));
        let round = sizes.iter().find(|s| s.key == side).expect("the round size");
        assert!(round.wall.base.z < -5.0, "{cmd}: beside the shape, {:?}", round.wall);
        pull(&mut h, "height", [0.0, 0.0, -20.0], [0.0, 0.0, -30.0]);
        assert_eq!(mm(&h, "height"), -30.0, "{cmd}");
        pull(&mut h, "height", [0.0, 0.0, -30.0], [0.0, 0.0, 30.0]);
        assert!(mm(&h, "height") < 0.0, "{cmd}: {}", size_text(&h, "height"));
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        assert!(low.z < 0.0 && high.z.abs() < 1e-6, "{cmd}: {low:?} {high:?}");
    }
}

/// The outside and the top of the ring, whose hole stays open: the major radius above the minor.
#[test]
fn a_toruss_radii_are_pulled_and_its_ring_stays_open() {
    let mut h = sized("solid.torus", &[("major", "20"), ("minor", "5")]);
    assert_eq!(arrows(&mut h), ["major", "minor"]);
    let right = h.app.cam.basis().0;
    let out = |r: f64, z: f64| [right.x * r, right.y * r, z];
    pull(&mut h, "major", out(25.0, 0.0), out(30.0, 0.0));
    pull(&mut h, "minor", out(25.0, 5.0), out(25.0, 8.0));
    assert_eq!([mm(&h, "major"), mm(&h, "minor")], [25.0, 8.0]);
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    let expected = 2.0 * std::f64::consts::PI * std::f64::consts::PI * 25.0 * 64.0;
    assert!((volume - expected).abs() < 1e-3 * expected, "{volume} {expected}");
    assert!(near(low, [-33.0, -33.0, -8.0], 0.1) && near(high, [33.0, 33.0, 8.0], 0.1), "{low:?} {high:?}");
    let (name, _) = last(&h);
    for ctrl in [false, true] {
        for (key, wall, to) in [("minor", out(25.0, 8.0), out(25.0, 60.0)), ("major", out(33.0, 0.0), out(-10.0, 0.0))] {
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
            h.settle();
            let (from, to) = pull_points(&mut h, key, wall, to);
            h.step(&json!({"drag": [from, to], "ctrl": ctrl})).unwrap();
            h.settle();
            let (major, minor) = (mm(&h, "major"), mm(&h, "minor"));
            assert!(major > minor && major - minor < 3.0, "{key}, free {ctrl}: {major} {minor}");
            escape(&mut h);
            h.settle();
        }
    }
}

/// The box a wedge is made in, and the four sides of its small face, which keeps some area or
/// closes to an edge.
#[test]
fn a_wedges_seven_sizes_are_pulled_each_alone() {
    const SIZES: [(&str, &str); 7] =
        [("length", "40"), ("width", "30"), ("height", "20"), ("top_x_min", "10"), ("top_x_max", "30"), ("top_z_min", "5"), ("top_z_max", "15")];
    let read = |h: &Harness| SIZES.map(|(key, _)| mm(h, key));
    let mut h = sized("solid.wedge", &SIZES);
    assert_eq!(arrows(&mut h), ["height", "length", "top_x_max", "top_x_min", "top_z_max", "top_z_min", "width"]);
    // Each wall by itself, the small face past the box too.
    for (i, wall, to, is) in [
        (0, [40.0, 0.0, 10.0], [50.0, 0.0, 10.0], 50.0),
        (1, [20.0, 30.0, 10.0], [20.0, 40.0, 10.0], 40.0),
        (2, [20.0, 0.0, 20.0], [20.0, 0.0, 30.0], 30.0),
        (3, [10.0, 30.0, 10.0], [-5.0, 30.0, 10.0], -5.0),
        (4, [30.0, 30.0, 10.0], [25.0, 30.0, 10.0], 25.0),
        (5, [20.0, 30.0, 5.0], [20.0, 30.0, 2.0], 2.0),
        (6, [20.0, 30.0, 15.0], [20.0, 30.0, 25.0], 25.0),
    ] {
        let mut expected = read(&h);
        pull(&mut h, SIZES[i].0, wall, to);
        expected[i] = is;
        assert_eq!(read(&h), expected, "{}", SIZES[i].0);
        set_size(&mut h, SIZES[i].0, SIZES[i].1);
        h.settle();
    }
    pull(&mut h, "top_x_max", [30.0, 30.0, 10.0], [35.0, 30.0, 10.0]);
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    // Between 40 × 20 and 25 × 10, 30 mm apart, by the area halfway (32.5 × 15).
    let expected = 30.0 / 6.0 * (800.0 + 4.0 * 32.5 * 15.0 + 250.0);
    assert!((volume - expected).abs() < 1e-3, "{volume} {expected}");
    assert!(near(low, [0.0; 3], 1e-6) && near(high, [40.0, 30.0, 20.0], 1e-6), "{low:?} {high:?}");
    // Edit Feature: a side stops at the one across, where the face is an edge, and then the other
    // two may not meet as well.
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    pull(&mut h, "top_x_min", [10.0, 30.0, 10.0], [60.0, 30.0, 10.0]);
    assert_eq!([mm(&h, "top_x_min"), mm(&h, "top_x_max")], [35.0, 35.0]);
    pull(&mut h, "top_z_max", [35.0, 30.0, 15.0], [35.0, 30.0, -20.0]);
    assert!(mm(&h, "top_z_max") > 5.0 && mm(&h, "top_z_max") < 8.0, "{}", size_text(&h, "top_z_max"));
    ok(&mut h);
}

/// The outside of the wire, and the end of the climb: by the pitch, or by the height where the
/// window asks for that. The axis, the start and what the window counts by stay.
#[test]
fn a_coils_diameter_and_its_pitch_or_height_are_pulled() {
    let coil = [("diameter", "40"), ("revolutions", "4"), ("pitch", "8"), ("section_size", "3")];
    let mut h = sized("solid.coil", &coil);
    assert_eq!(arrows(&mut h), ["diameter", "pitch"]);
    let right = h.app.cam.basis().0;
    let out = |r: f64, z: f64| [right.x * r, right.y * r, z];
    pull(&mut h, "pitch", [0.0, 0.0, 32.0], [0.0, 0.0, 40.0]);
    assert!((mm(&h, "pitch") - 10.0).abs() < 1e-9, "four turns share the way: {}", size_text(&h, "pitch"));
    pull(&mut h, "diameter", out(21.5, 20.0), out(26.5, 20.0));
    assert_eq!([size_text(&h, "revolutions").as_str(), size_text(&h, "section_size").as_str()], ["4", "3"]);
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    let length = 4.0 * (std::f64::consts::PI * 50.0).det_hypot(10.0);
    let expected = std::f64::consts::PI * 1.5 * 1.5 * length;
    assert!((volume - expected).abs() < 1e-2 * expected, "{volume} {expected}");
    assert!((low.z + 1.5).abs() < 0.1 && (high.z - 41.5).abs() < 0.1, "{low:?} {high:?}");
    // Edit Feature: the turns do not run into each other, and the wire does not reach the axis.
    let (name, _) = last(&h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    pull(&mut h, "pitch", [0.0, 0.0, 40.0], [0.0, 0.0, -40.0]);
    pull(&mut h, "diameter", out(26.5, 7.0), out(-20.0, 7.0));
    assert!(mm(&h, "pitch") > 3.0 && mm(&h, "pitch") < 4.5, "{}", size_text(&h, "pitch"));
    assert!(mm(&h, "diameter") > 3.0 && mm(&h, "diameter") < 5.5, "{}", size_text(&h, "diameter"));

    // By its height, to the wire's middle or over all, with either of the other two.
    for (by, measure, end, top) in [("height_pitch", None, 32.0, 41.5), ("height_revolutions", Some("overall"), 30.5, 38.5)] {
        let mut h = sized("solid.coil", &coil);
        let extra = &mut h.app.dialog.as_mut().unwrap().extra;
        extra.insert("size_by".into(), json!(by));
        extra.insert("coil_height".into(), json!("32"));
        if let Some(measure) = measure {
            extra.insert("height_measure".into(), json!(measure));
        }
        h.settle();
        assert_eq!(arrows(&mut h), ["diameter", "height"], "{by}");
        pull(&mut h, "height", [0.0, 0.0, end], [0.0, 0.0, end + 8.0]);
        assert_eq!(mm(&h, "coil_height"), 40.0, "{by}");
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        assert!((low.z + 1.5).abs() < 0.1 && (high.z - top).abs() < 0.1, "{by}: {low:?} {high:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.features.is_empty(), "{by}: one step");
    }
}

/// A pitch below zero climbs down, and so does a reversed coil: the arrow is where the coil ends.
/// A sketch's section has its size and place from the sketch, so only the climb is pulled.
#[test]
fn a_coils_arrow_follows_the_way_it_climbs_and_a_drawn_section_has_no_diameter() {
    for reversed in [false, true] {
        let mut h = sized("solid.coil", &[("pitch", if reversed { "8" } else { "-8" })]);
        if reversed {
            h.app.dialog.as_mut().unwrap().extra.insert("reversed".into(), json!(true));
            h.settle();
        }
        pull(&mut h, "pitch", [0.0, 0.0, -32.0], [0.0, 0.0, -40.0]);
        assert_eq!(mm(&h, "pitch"), if reversed { 10.0 } else { -10.0 });
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        assert!((low.z + 41.5).abs() < 0.1 && (high.z - 1.5).abs() < 0.1, "{low:?} {high:?}");
    }
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let sketch = h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [20, 5], "radius": 2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let made = h.app.run("solid.coil", json!({"sketch": sketch, "axis": "Z", "pitch": 8, "revolutions": 4})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    let (_, low, high) = measured(&mut h);
    h.settle();
    look(&mut h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    assert_eq!(arrows(&mut h), ["pitch"]);
    // The section's middle after the last turn.
    let end = high.z - 2.0;
    assert!((high.z - low.z - 36.0).abs() < 0.1, "{low:?} {high:?}");
    let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().unwrap(), &|_, _| None);
    let wall = sizes[0].wall.at(8.0);
    assert!(near(wall, [0.0, 0.0, end], 0.1), "{wall:?} {end}");
    pull(&mut h, "pitch", [0.0, 0.0, end], [0.0, 0.0, end + 8.0]);
    ok(&mut h);
    let (_, now, top) = measured(&mut h);
    assert!((now.z - low.z).abs() < 0.1 && (top.z - high.z - 8.0).abs() < 0.1, "{now:?} {top:?}");
}

#[test]
fn a_box_placed_by_its_centre_or_on_a_face_grows_from_there() {
    let mut h = sized("solid.box", &[("length", "20"), ("width", "20"), ("height", "20")]);
    h.app.dialog.as_mut().unwrap().extra.insert("center".into(), json!(["5", "0", "0"]));
    h.settle();
    pull(&mut h, "length", [15.0, 0.0, 0.0], [20.0, 0.0, 0.0]);
    assert!((mm(&h, "length") - 30.0).abs() < 1e-9, "both sides move: {}", size_text(&h, "length"));
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(near(low, [-10.0, -10.0, -10.0], 1e-6) && near(high, [20.0, 10.0, 10.0], 1e-6), "{low:?} {high:?}");
    // Hanging under a face: the bottom moves, down, and the other sizes both ways.
    let mut h = sized("solid.box", &[("length", "20"), ("width", "20"), ("height", "20")]);
    let Some(Kind::Primitive { at, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a primitive's window") };
    *at = Some((Vec3::ZERO, Some(Vec3::new(0.0, 0.0, -1.0))));
    h.settle();
    pull(&mut h, "height", [0.0, 0.0, -20.0], [0.0, 0.0, -30.0]);
    pull(&mut h, "width", [0.0, 10.0, -15.0], [0.0, 15.0, -15.0]);
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!(near(low, [-10.0, -15.0, -30.0], 1e-6) && near(high, [10.0, 15.0, 0.0], 1e-6), "{low:?} {high:?}");
}

/// A pull never replaces a formula by a number: such a field has no arrow, and neither has one that
/// names a parameter whose value is a formula.
#[test]
fn a_size_that_is_a_formula_has_no_arrow_and_stays() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    h.app.run("parameters.add", json!({"name": "h", "expression": "40 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "half", "expression": "h / 2"})).unwrap();
    for text in ["h / 2", "half", "h + 0 mm", "depth = 20"] {
        set_size(&mut h, "height", text);
        h.settle();
        assert_eq!(arrows(&mut h), ["length", "width"], "{text}");
    }
    set_size(&mut h, "height", "h / 2");
    h.settle();
    // The other arrows stand at half the height the formula gives.
    pull(&mut h, "length", [40.0, 15.0, 10.0], [30.0, 15.0, 10.0]);
    ok(&mut h);
    let (_, kind) = last(&h);
    let FeatureKind::Box { length, height, .. } = &kind else { panic!("a Box: {kind:?}") };
    assert_eq!((value(&h, length), height.to_string().as_str()), (30.0, "h / 2"));
    // A number again: the arrow is back.
    let mut h = sized("solid.box", &[("height", "abc")]);
    assert_eq!(arrows(&mut h), ["length", "width"]);
    set_size(&mut h, "height", "12.5 mm");
    h.settle();
    assert_eq!(arrows(&mut h), ["height", "length", "width"]);
}

/// The value of the design's parameter `name`, as written.
fn parameter(h: &Harness, name: &str) -> String {
    h.app.session.doc.param(name).unwrap().expr.clone()
}

/// The sizes of the open window with their walls; round shapes' to the right of the view.
fn walls(h: &Harness) -> Vec<super::sizes::Size> {
    let right = h.app.cam.basis().0;
    super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("its window"), &|_, _| Some(right))
}

/// Pull the arrow of `key` until its size is `to` (mm), from where the window has its wall now.
fn pull_to(h: &mut Harness, key: &str, to: f64) {
    let size = walls(h).into_iter().find(|s| s.key == key).unwrap_or_else(|| panic!("no size {key}"));
    let at = |p: Vec3| [p.x, p.y, p.z];
    // A coil's height has its own field and the arrow every height has.
    let arrow = if key == "coil_height" { "height" } else { key };
    pull(h, arrow, at(size.wall.at(size.mm.expect("a size"))), at(size.wall.at(to)));
}

/// The size (mm) the window shows for `key`, with its parameters as they are pulled.
fn shown_mm(h: &Harness, key: &str) -> f64 {
    walls(h).into_iter().find(|s| s.key == key).and_then(|s| s.mm).unwrap_or_else(|| panic!("no size {key}"))
}

fn edit_last(h: &mut Harness) {
    let name = last(h).0;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
}

/// #41195: a field that only names a parameter keeps the name, and its arrow changes the
/// parameter: in the window until OK, with the shape in one step for Undo, and not at all by
/// Cancel. In a new box and in Edit Feature, in both window sizes.
#[test]
fn a_pull_on_a_parameters_name_changes_the_parameter() {
    for size in [[1280.0, 720.0], [960.0, 600.0]] {
        let mut h = sized("solid.box", &[("length", "40"), ("width", "30")]);
        h.step(&json!({"call": "ui.resize", "params": {"width": size[0], "height": size[1]}})).unwrap();
        h.app.run("parameters.add", json!({"name": "h", "expression": "20 mm"})).unwrap();
        set_size(&mut h, "height", "h");
        h.settle();
        look(&mut h);
        assert_eq!(arrows(&mut h), ["height", "length", "width"], "{size:?}");
        pull(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
        assert_eq!((size_text(&h, "height").as_str(), parameter(&h, "h").as_str()), ("h", "20 mm"), "{size:?}: held in the window");
        assert!((shown_mm(&h, "height") - 30.0).abs() < 1e-9);
        ok(&mut h);
        let (volume, _, high) = measured(&mut h);
        assert!((volume - 36_000.0).abs() < 1e-3 && near(high, [40.0, 30.0, 30.0], 1e-6), "{size:?}: {volume} {high:?}");
        let FeatureKind::Box { height, .. } = last(&h).1 else { panic!("a Box") };
        assert_eq!((height.to_string().as_str(), value(&h, "h")), ("h", 30.0));

        // Edit Feature: Cancel leaves the parameter, OK sets it, one Undo takes it back.
        edit_last(&mut h);
        pull(&mut h, "height", [20.0, 15.0, 30.0], [20.0, 15.0, 10.0]);
        assert!((shown_mm(&h, "height") - 10.0).abs() < 1e-9);
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none() && value(&h, "h") == 30.0, "Cancel changes nothing");
        edit_last(&mut h);
        let undo = h.app.session.undo.len();
        pull(&mut h, "height", [20.0, 15.0, 30.0], [20.0, 15.0, 10.0]);
        ok(&mut h);
        assert_eq!(h.app.session.undo.len(), undo + 1, "one step");
        assert!((measured(&mut h).0 - 12_000.0).abs() < 1e-3 && value(&h, "h") == 10.0);
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!((value(&h, "h"), h.app.session.doc.features.len(), h.app.session.doc.marker), (30.0, 1, None));
        assert!((measured(&mut h).0 - 36_000.0).abs() < 1e-3);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((value(&h, "h"), h.app.session.doc.features.len()), (20.0, 0), "the box and its parameter in one step");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!((value(&h, "h"), h.app.session.doc.features.len()), (30.0, 1));
    }
}

/// Every arrow of every shape, on a field that names a parameter, new and in Edit Feature: the
/// parameter gets the size pulled (a diameter's wall goes half as far, a radius's all the way),
/// the other sizes stay, and Esc puts it back.
#[test]
fn every_arrow_of_every_shape_changes_the_parameter_its_field_names() {
    // The shape, its other fields, and each arrow with the size it is pulled to.
    type Case = (&'static str, &'static [(&'static str, &'static str)], &'static [(&'static str, f64)]);
    const CASES: [Case; 9] = [
        ("solid.box", &[], &[("length", 30.0), ("width", 30.0), ("height", 30.0)]),
        ("solid.cylinder", &[], &[("diameter", 30.0), ("height", 30.0)]),
        ("solid.cylinder", &[("radius", "10")], &[("radius", 15.0)]),
        ("solid.sphere", &[], &[("diameter", 30.0)]),
        ("solid.cone", &[], &[("diameter", 30.0), ("top_diameter", 16.0), ("height", 30.0)]),
        ("solid.cone", &[("radius", "10"), ("top_radius", "5")], &[("radius", 15.0), ("top_radius", 8.0)]),
        ("solid.torus", &[], &[("major", 30.0), ("minor", 8.0)]),
        (
            "solid.wedge",
            &[("length", "40"), ("width", "30"), ("height", "20"), ("top_x_min", "10"), ("top_x_max", "30"), ("top_z_min", "4"), ("top_z_max", "12")],
            &[("length", 50.0), ("width", 40.0), ("height", 30.0), ("top_x_min", 5.0), ("top_x_max", 38.0), ("top_z_min", 2.0), ("top_z_max", 18.0)],
        ),
        ("solid.coil", &[], &[("diameter", 30.0), ("pitch", 10.0)]),
    ];
    for (cmd, fields, pulls) in CASES {
        for (key, to) in pulls {
            let mut h = sized(cmd, &[]);
            for (key, text) in fields {
                if key.ends_with("radius") { set_size_kind(&mut h, key, text) } else { set_size(&mut h, key, text) }
            }
            h.settle();
            look(&mut h);
            let was = mm(&h, key);
            let others = |h: &Harness| walls(h).into_iter().filter(|s| s.key != *key).map(|s| (s.key, s.mm)).collect::<Vec<_>>();
            h.app.run("parameters.add", json!({"name": "size", "expression": format!("{was} mm")})).unwrap();
            set_size(&mut h, key, "size");
            h.settle();
            let kept = others(&h);
            // Esc during the pull.
            let wall = walls(&h).into_iter().find(|s| s.key == *key).unwrap().wall;
            let at = |v: f64| [wall.at(v).x, wall.at(v).y, wall.at(v).z];
            let (from, away) = pull_points(&mut h, key, at(was), at(*to));
            pointer(&mut h, from, None);
            pointer(&mut h, from, Some(true));
            pointer(&mut h, away, None);
            assert!((shown_mm(&h, key) - to).abs() < 1e-6, "{cmd} {key}: pulled to {}", shown_mm(&h, key));
            escape(&mut h);
            pointer(&mut h, away, Some(false));
            h.settle();
            assert!(h.app.dialog.is_some() && (shown_mm(&h, key) - was).abs() < 1e-9, "{cmd} {key}: put back");
            // A new shape.
            pull_to(&mut h, key, *to);
            assert_eq!((size_text(&h, key).as_str(), others(&h)), ("size", kept.clone()), "{cmd} {key}");
            ok(&mut h);
            assert!((value(&h, "size") - to).abs() < 1e-6, "{cmd} {key}: {}", value(&h, "size"));
            // Edit Feature, back to where it was.
            edit_last(&mut h);
            pull_to(&mut h, key, was.max(1.0));
            assert_eq!(size_text(&h, key), "size", "{cmd} {key}");
            ok(&mut h);
            assert!((value(&h, "size") - was.max(1.0)).abs() < 1e-6, "{cmd} {key}: {} in Edit Feature", value(&h, "size"));
            h.app.run("edit.undo", json!({})).unwrap();
            assert!((value(&h, "size") - to).abs() < 1e-6, "{cmd} {key}: Undo of the edit");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(h.app.session.doc.features.is_empty() && (value(&h, "size") - was).abs() < 1e-9, "{cmd} {key}: Undo of the shape");
        }
    }
}

/// A coil sized by its height pulls the parameter of that field, and one its window hides stays.
#[test]
fn a_coils_height_changes_the_parameter_it_names() {
    let mut h = sized("solid.coil", &[]);
    h.app.run("parameters.add", json!({"name": "tall", "expression": "32 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "p", "expression": "8 mm"})).unwrap();
    set_size(&mut h, "pitch", "p");
    h.settle();
    pull_to(&mut h, "pitch", 10.0);
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("size_by".into(), json!("height_revolutions"));
    d.extra.insert("coil_height".into(), json!("tall"));
    h.settle();
    pull_to(&mut h, "coil_height", 40.0);
    ok(&mut h);
    assert_eq!((value(&h, "tall"), value(&h, "p")), (40.0, 8.0));
}

/// A cylinder placed from an edge of a plate whose height is the same parameter: the edge is found
/// where it was picked, before the parameter moves it, and one Undo takes back both.
#[test]
fn a_cylinder_placed_from_an_edge_keeps_it_when_the_parameter_moves_the_edge() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "a", "expression": "10 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": "a", "operation": "new"})).unwrap();
    h.app
        .run("solid.cylinder", json!({"radius": 4, "height": "a", "base": [30, 25, 10], "axis": [0, 0, 1], "references": [{"edge": [0, 20, 10], "distance": "30 mm"}], "operation": "join"}))
        .unwrap();
    edit_last(&mut h);
    look(&mut h);
    pull_to(&mut h, "height", 15.0);
    ok(&mut h);
    assert_eq!(value(&h, "a"), 15.0);
    let FeatureKind::Cylinder { height, references, .. } = last(&h).1 else { panic!("a Cylinder") };
    assert_eq!((height.to_string().as_str(), references.len()), ("a", 1));
    let volume = measured(&mut h).0;
    assert!(volume > 60.0 * 40.0 * 15.0, "{volume}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!((value(&h, "a"), h.app.session.doc.features.len(), h.app.session.doc.marker), (10.0, 2, None));
}

/// A box and a wedge centred on a face stand there about their parameter's new size too.
#[test]
fn a_box_on_a_face_stays_centred_when_its_parameter_is_pulled() {
    for cmd in ["solid.box", "solid.wedge"] {
        let mut h = sized(cmd, &[]);
        h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
        set_size(&mut h, "length", "a");
        let Some(Kind::Primitive { at, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a primitive") };
        *at = Some((Vec3::ZERO, Some(Vec3::Z)));
        h.settle();
        look(&mut h);
        pull_to(&mut h, "length", 30.0);
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        assert!((low.x + 15.0).abs() < 1e-6 && (high.x - 15.0).abs() < 1e-6, "{cmd}: {low:?} {high:?}");
    }
}

/// Two fields with one parameter, and a formula and a place with it: all follow, the arrows stand
/// on the walls, and the wall pulled is under the pointer though more than its size moves it.
#[test]
fn fields_that_share_a_parameter_follow_together() {
    let mut h = sized("solid.box", &[]);
    h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
    for (key, text) in [("length", "a"), ("width", "a"), ("height", "a / 2")] {
        set_size(&mut h, key, text);
    }
    h.app.dialog.as_mut().unwrap().extra.insert("corner".into(), json!(["-a / 2", "0", "0"]));
    h.settle();
    look(&mut h);
    assert_eq!(arrows(&mut h), ["length", "width"], "the formula has none");
    // The wall at 10 goes to 15: half as far as the length, whose other half goes the other way.
    let (from, to) = pull_points(&mut h, "length", [10.0, 10.0, 5.0], [15.0, 10.0, 5.0]);
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, to, None);
    let at_once = shown_mm(&h, "length");
    h.frames(3);
    assert!((at_once - 30.0).abs() < 1e-6 && shown_mm(&h, "length") == at_once, "{at_once}: under the pointer, and it stays there");
    pointer(&mut h, to, Some(false));
    h.settle();
    for size in walls(&h) {
        let wall = match size.key {
            "length" => [15.0, 15.0, 7.5],
            "width" => [0.0, 30.0, 7.5],
            _ => [0.0, 15.0, 15.0],
        };
        assert!(near(size.wall.at(size.mm.unwrap()), wall, 1e-6), "{size:?}");
    }
    ok(&mut h);
    let (volume, low, high) = measured(&mut h);
    assert!(
        (volume - 13_500.0).abs() < 1e-3 && near(low, [-15.0, 0.0, 0.0], 1e-6) && near(high, [15.0, 30.0, 15.0], 1e-6),
        "{volume} {low:?} {high:?}"
    );
    let FeatureKind::Box { length, width, height, .. } = last(&h).1 else { panic!("a Box") };
    assert_eq!([length.to_string(), width.to_string(), height.to_string()], ["a", "a", "a / 2"]);
}

/// The limits are those of a number: never zero or below, but for the top of a cone, and there
/// only while the foot does not go with it.
#[test]
fn a_parameter_is_pulled_no_further_than_its_size_may_go() {
    let far = |cmd: &str, fields: &[(&str, &str)], key: &str| {
        let mut h = sized(cmd, &[]);
        h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
        for (key, text) in fields {
            set_size(&mut h, key, text);
        }
        h.settle();
        look(&mut h);
        pull_to(&mut h, key, -15.0);
        let end = shown_mm(&h, key);
        ok(&mut h);
        assert!((value(&h, "a") - end).abs() < 1e-9);
        end
    };
    for (cmd, key) in [("solid.box", "height"), ("solid.cylinder", "diameter"), ("solid.sphere", "diameter"), ("solid.cone", "diameter")] {
        assert!(far(cmd, &[(key, "a")], key) > 0.0, "{cmd} {key}");
    }
    assert_eq!(far("solid.cone", &[("diameter", "40"), ("top_diameter", "a")], "top_diameter"), 0.0, "a point");
    assert!(far("solid.cone", &[("diameter", "a"), ("top_diameter", "a")], "top_diameter") > 0.0);
    assert!(far("solid.cone", &[("diameter", "a * 2"), ("top_diameter", "a")], "top_diameter") > 0.0);
}

/// A parameter keeps its unit, whatever unit the design is in; one without a unit stays a number.
/// A name for another parameter passes the pull on.
#[test]
fn a_pulled_parameter_keeps_its_unit() {
    let pulled = |units: &str, expression: &str, unit: &str, text: &str, to: f64| {
        let mut h = sized("solid.box", &[]);
        h.app.run("document.units", json!({"units": units})).unwrap();
        h.app.run("parameters.add", json!({"name": "h", "expression": expression, "unit": unit})).unwrap();
        h.app.run("parameters.add", json!({"name": "same", "expression": "h", "unit": unit})).unwrap();
        set_size(&mut h, "height", text);
        h.settle();
        look(&mut h);
        pull_to(&mut h, "height", to);
        assert!((shown_mm(&h, "height") - to).abs() < 1e-6, "{expression}: {}", shown_mm(&h, "height"));
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        assert!((high.z - low.z - to).abs() < 1e-6, "{expression}: {low:?} {high:?}");
        assert_eq!(parameter(&h, "same"), "h");
        parameter(&h, "h")
    };
    assert_eq!(pulled("mm", "1 in", "mm", "h", 50.0), "1.96850393701 in");
    assert_eq!(pulled("mm", "2 cm", "mm", "same", 30.0), "3 cm");
    assert_eq!(pulled("mm", "20", "", "h", 30.0), "30");
    assert_eq!(pulled("in", "20 mm", "mm", "h", 25.4), "25.4 mm");
    assert_eq!(pulled("in", "1", "in", "h", 50.8), "2 in");
}

/// The box beside the arrow shows the parameter with its value: another value typed there is the
/// parameter's, and anything else is the shape's own size again.
#[test]
fn the_parameter_and_its_value_show_beside_the_arrow() {
    let named = || {
        let mut h = sized("solid.box", &[("length", "40"), ("width", "30")]);
        h.app.run("parameters.add", json!({"name": "h", "expression": "20 mm"})).unwrap();
        set_size(&mut h, "height", "h");
        h.settle();
        look(&mut h);
        pull(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
        h
    };
    let shown = |h: &Harness| super::parameters::shown(h.app.dialog.as_ref().unwrap(), "h").unwrap();
    let mut h = named();
    assert!(shown(&h).starts_with("h = 30"), "{}", shown(&h));
    h.step(&json!({"text": "h = 25 mm"})).unwrap();
    h.settle();
    assert_eq!((shown(&h).as_str(), size_text(&h, "height").as_str(), shown_mm(&h, "height")), ("h = 25 mm", "h", 25.0));
    ok(&mut h);
    assert_eq!(value(&h, "h"), 25.0);
    let mut h = named();
    h.step(&json!({"text": "12"})).unwrap();
    h.settle();
    assert_eq!(size_text(&h, "height"), "12");
    ok(&mut h);
    let (_, _, high) = measured(&mut h);
    assert_eq!((value(&h, "h"), high.z), (20.0, 12.0), "the parameter is not the box's any more");
}

/// A ring pulled wider takes a tube the ring it was before would not have: OK sets the parameter
/// before it makes the shape.
#[test]
fn ok_sets_the_parameter_before_it_makes_the_shape() {
    let mut h = sized("solid.torus", &[]);
    h.app.run("parameters.add", json!({"name": "ring", "expression": "20 mm"})).unwrap();
    set_size(&mut h, "major", "ring");
    h.settle();
    look(&mut h);
    pull_to(&mut h, "major", 40.0);
    set_size(&mut h, "minor", "25");
    h.settle();
    ok(&mut h);
    assert_eq!((value(&h, "ring"), h.app.session.doc.features.len()), (40.0, 1));
}

/// The points the shape's walls stand at, by field.
fn wall_points(h: &Harness) -> Vec<(&'static str, Vec3)> {
    walls(h).into_iter().map(|size| (size.key, size.wall.at(size.mm.expect("a size")))).collect()
}

/// Opens a window with `open` that uses the parameter `a`, holds 30 mm for it, and checks that the
/// walls stand during the pull where Edit Feature finds them after OK.
fn placed_by_its_parameter(open: impl Fn(&mut Harness)) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
    open(&mut h);
    h.settle();
    look(&mut h);
    let before = wall_points(&h);
    let d = h.app.dialog.as_mut().expect("its window");
    super::parameters::pulled(&h.app.session.doc, d, "a", "30 mm");
    h.settle();
    let held = wall_points(&h);
    assert!(held.iter().zip(&before).all(|(held, before)| held.1.dist(before.1) > 1.0), "{held:?} {before:?}");
    ok(&mut h);
    assert_eq!(value(&h, "a"), 30.0);
    edit_last(&mut h);
    let made = wall_points(&h);
    let same = |(a, b): (&(&str, Vec3), &(&str, Vec3))| a.0 == b.0 && a.1.dist(b.1) < 1e-6;
    assert!(held.len() == made.len() && held.iter().zip(&made).all(same), "{held:?} {made:?}");
}

/// What places the shape reads the value the window holds for the parameter, as its sizes do: here
/// the origin of a typed axis, with the placement marker on it.
#[test]
fn a_pulled_parameter_moves_the_origin_of_a_typed_axis() {
    let coil = |h: &mut Harness| {
        start(h, "solid.coil");
        set_size(h, "diameter", "a");
        h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), json!({"origin": ["a", "0", "0"], "dir": [0, 0, 1]}));
    };
    placed_by_its_parameter(coil);
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
    coil(&mut h);
    h.settle();
    let d = h.app.dialog.as_mut().expect("its window");
    super::parameters::pulled(&h.app.session.doc, d, "a", "30 mm");
    h.settle();
    assert!(near(place(&h).0, [30.0, 0.0, 0.0], 1e-9), "{:?}", place(&h));
}

/// The same for an axis typed as expressions.
#[test]
fn a_pulled_parameter_turns_an_axis_typed_as_expressions() {
    placed_by_its_parameter(|h| {
        let axis = json!(["0", "sin(a / 1 mm * 1 deg)", "cos(a / 1 mm * 1 deg)"]);
        h.app.run("solid.cylinder", json!({"radius": 4, "height": "a", "base": [100, 100, 50], "axis": axis, "operation": "new"})).unwrap();
        edit_last(h);
    });
}

/// The same for the distance a cylinder was saved with from an edge. It is tilted, so the window
/// does not show it on its face with the edge picked.
#[test]
fn a_pulled_parameter_moves_a_cylinder_along_its_saved_distance() {
    placed_by_its_parameter(|h| {
        h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10, "operation": "new"})).unwrap();
        let (axis, references) = (json!(["0", "sin(20 deg)", "cos(20 deg)"]), json!([{"edge": [0, 20, 10], "distance": "a"}]));
        let p = json!({"radius": 4, "height": "a", "base": [20, 25, 10], "axis": axis, "references": references, "operation": "new"});
        h.app.run("solid.cylinder", p).unwrap();
        edit_last(h);
    });
}

/// A wall that does not go evenly with the parameter, here by its square, has no arrow: no share
/// of the value says how far it goes. One that turns uneven during a pull is pulled to its end.
#[test]
fn a_wall_that_goes_unevenly_with_its_parameter_has_no_arrow() {
    let open = |place: &str| {
        let mut h = sized("solid.box", &[("length", "40"), ("width", "30")]);
        h.app.run("parameters.add", json!({"name": "a", "expression": "20 mm"})).unwrap();
        set_size(&mut h, "height", "a");
        h.app.dialog.as_mut().unwrap().extra.insert("corner".into(), json!(["0", "0", place]));
        h.settle();
        look(&mut h);
        h
    };
    assert_eq!(arrows(&mut open("a * a / 40 mm")), ["length", "width"]);
    let mut h = open("max(a, 25 mm)");
    assert_eq!(arrows(&mut h), ["height", "length", "width"]);
    let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 45.0], [20.0, 15.0, 65.0]);
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    for step in 1..=20 {
        let at = |i: usize| from[i] + (to[i] - from[i]) * f64::from(step) / 20.0;
        pointer(&mut h, [at(0), at(1)], None);
    }
    assert!((shown_mm(&h, "height") - 40.0).abs() < 1e-6, "{}", shown_mm(&h, "height"));
    pointer(&mut h, to, Some(false));
}

/// A ring stays open when one parameter moves both its radii: the limit is where they meet, not
/// where the other one is now, and a formula that brings it nearer unevenly holds the pull too.
#[test]
fn a_ring_stays_open_when_a_parameter_moves_both_radii() {
    for (major, expression, end) in [("30 mm - a", "10 mm", Some(14.0)), ("a + 5 mm", "10 mm", None), ("400 mm / (a / 1 mm)", "10 mm", Some(20.0))] {
        let mut h = sized("solid.torus", &[]);
        h.app.run("parameters.add", json!({"name": "a", "expression": expression})).unwrap();
        set_size(&mut h, "major", major);
        set_size(&mut h, "minor", "a");
        h.settle();
        look(&mut h);
        pull_to(&mut h, "minor", 25.0);
        let (minor, ring) = (shown_mm(&h, "minor"), shown_mm(&h, "major"));
        assert!(minor > 10.0 && minor < ring, "{major}: {minor} in {ring}");
        match end {
            Some(end) => assert!(minor <= end, "{major}: {minor}"),
            None => assert_eq!(minor, 25.0, "{major}: nothing holds it"),
        }
        ok(&mut h);
        assert_eq!((value(&h, "a"), h.app.session.doc.features.len()), (minor, 1), "{major}");
    }
}

/// The name of another feature's input that is a plain number, a coil's revolutions, stays one:
/// it is read in the design's unit, here inches, and no unit is written to it.
#[test]
fn a_pull_on_a_features_unitless_input_writes_a_number() {
    let mut h = Harness::new();
    h.app.run("solid.coil", json!({"diameter": 40, "revolutions": 4, "pitch": 8, "section_size": 3})).unwrap();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let doc = h.app.session.doc.clone();
    let unitless = |x: &(String, String, solidcraft_engine::doc::expr::Kind)| x.2 == solidcraft_engine::doc::expr::Kind::Unitless;
    let (turns, ..) = doc.all_param_exprs().into_iter().find(unitless).expect("the revolutions");
    start(&mut h, "solid.box");
    set_size(&mut h, "height", &turns);
    h.app.dialog.as_mut().unwrap().extra.insert("corner".into(), json!(["100", "0", "0"]));
    h.settle();
    look(&mut h);
    let d = h.app.dialog.as_mut().expect("its window");
    super::parameters::pulled(&h.app.session.doc, d, &turns, "7 in");
    h.settle();
    assert!((shown_mm(&h, "height") - 7.0 * 25.4).abs() < 1e-9, "{}", shown_mm(&h, "height"));
    ok(&mut h);
    let kept = h.app.session.doc.all_param_exprs().into_iter().find(|x| x.0 == turns).expect("the revolutions").1;
    assert_eq!((kept.as_str(), h.app.session.doc.features.len()), ("7", 2));
}

/// A typed axis is no pick of the model: OK sets the parameter before it makes the shape, so a
/// section the coil before the pull was too small for is taken.
#[test]
fn ok_sets_the_parameter_before_a_shape_with_a_typed_axis() {
    let mut h = sized("solid.coil", &[("section_size", "3"), ("pitch", "12"), ("revolutions", "1")]);
    h.app.run("parameters.add", json!({"name": "ring", "expression": "8 mm"})).unwrap();
    set_size(&mut h, "diameter", "ring");
    h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), json!({"origin": [0, 0, 0], "dir": [0, 0, 1]}));
    h.settle();
    look(&mut h);
    pull_to(&mut h, "diameter", 40.0);
    set_size(&mut h, "section_size", "10");
    h.settle();
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    ok(&mut h);
    assert_eq!((value(&h, "ring"), h.app.session.doc.features.len()), (40.0, 1));

    let commands = |command: &str, params: serde_json::Value| {
        let made = super::parameters::with_parameters(vec![(command.into(), params)], ("parameters.change".into(), json!({})));
        made.into_iter().map(|(command, _)| command).collect::<Vec<_>>()
    };
    for typed in [json!({"origin": ["a", 0, 0], "dir": [0, 0, 1]}), json!({"x": 0, "y": 0, "z": 1}), json!("Z"), json!([0, 0, 1])] {
        assert_eq!(commands("solid.coil", json!({"axis": typed})), ["parameters.change", "solid.coil"], "{typed}");
        let edit = json!({"command": "solid.coil", "params": {"axis": typed}});
        assert_eq!(commands("timeline.redefine", edit), ["parameters.change", "timeline.redefine"], "{typed}");
    }
    for picked in [json!({"edge": [0, 0, 5]}), json!({"type": "edge", "at": [0, 0, 5]})] {
        assert_eq!(commands("solid.coil", json!({"axis": picked})), ["solid.coil", "parameters.change"], "{picked}");
    }
}

/// In a turned component a cylinder placed off the middle of a reference circle has its arrows,
/// where it is built: the offset runs along the component's axes.
#[test]
fn the_arrows_of_a_turned_cylinder_on_a_reference_circle_stand_at_it() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
    // The component's X runs along the world's Y, its Y up.
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0]})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [100, 100, 0]})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 20, "base": [130, 130, 10], "axis": [0, 0, 1], "operation": "join"})).unwrap();
    let references = json!([{"circle": [135, 130, 10], "offset": ["15 mm", "8 mm"]}]);
    for cmd in ["solid.cylinder", "solid.cone"] {
        let sizes = if cmd == "solid.cone" { json!({"radius": 3, "top_radius": 2}) } else { json!({"radius": 3}) };
        let mut p = json!({"height": 12, "base": [130, 120, 10], "axis": [0, 0, 1], "references": references, "operation": "new"});
        p.as_object_mut().unwrap().extend(sizes.as_object().unwrap().clone());
        h.app.run(cmd, p).unwrap();
        let (_, low, high) = measured(&mut h);
        edit_last(&mut h);
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "{cmd}: not on its face in the window");
        let height = walls(&h).into_iter().find(|s| s.key == "height").unwrap_or_else(|| panic!("{cmd}: its height"));
        let middle = (low + high) * 0.5;
        assert!(near(height.wall.at(12.0), [middle.x, middle.y, high.z], 1e-3), "{cmd}: {:?} in {low:?} {high:?}", height.wall);
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        h.settle();
    }
}

/// In perspective an arrow is as long on the screen as its wall's own depth makes it, wherever the
/// camera's target is: one moved along the view changes nothing of what is seen.
#[test]
fn an_arrow_keeps_its_length_on_the_screen_in_perspective() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    h.app.ui.perspective = true;
    h.app.preferences.perspective_fov = 45_f64.to_radians();
    h.settle();
    let tips = |h: &mut Harness| ["length", "width", "height"].map(|key| h.at(&json!({"handle": format!("size:{key}")})).unwrap());
    let before = tips(&mut h);
    let away = h.app.cam.distance * 3.0;
    h.app.cam.target -= h.app.cam.back() * away;
    h.app.cam.distance += away;
    h.settle();
    let after = tips(&mut h);
    for (a, b) in before.iter().zip(&after) {
        assert!((a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5, "{before:?} {after:?}");
    }
}

#[test]
fn escape_during_a_pull_puts_the_size_back_and_keeps_the_window() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
    let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, middle, None);
    pointer(&mut h, to, None);
    assert!((mm(&h, "height") - 30.0).abs() < 1e-9, "{}", size_text(&h, "height"));
    escape(&mut h);
    assert_eq!(size_text(&h, "height"), "20", "as it was, to the letter");
    // Still pressed: the arrow rests until the button comes up, and Esc has nothing more to do.
    escape(&mut h);
    pointer(&mut h, middle, None);
    assert_eq!(size_text(&h, "height"), "20");
    pointer(&mut h, middle, Some(false));
    h.settle();
    assert!(h.app.dialog.is_some() && h.app.session.doc.features.is_empty());
    // Pull again, OK, and one Undo takes the shape away.
    pull(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
    ok(&mut h);
    assert!((measured(&mut h).0 - 36_000.0).abs() < 1e-3);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.features.is_empty(), "the window is one step");
    // What is typed while the arrow is held does not cost the size its way back.
    start(&mut h, "solid.box");
    set_size(&mut h, "height", "20");
    h.settle();
    look(&mut h);
    let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, to, None);
    h.frame_with(vec![egui::Event::Text("7".into())]);
    pointer(&mut h, to, None);
    escape(&mut h);
    assert_eq!(h.app.dialog.as_ref().map(|_| size_text(&h, "height")).as_deref(), Some("20"));
    pointer(&mut h, to, Some(false));
    h.settle();
    // Without a pull Esc closes the window, as ever.
    escape(&mut h);
    assert!(h.app.dialog.is_none());
}

/// Letting go of an arrow and Esc in one frame, as a slow frame has them, count in their order:
/// Esc first takes the pull back and the window stays; Esc after a pull that has ended closes the
/// window, as in a frame of its own. With the value's box in the view, which has the keyboard, and
/// without.
#[test]
fn letting_go_and_escape_in_one_frame_count_in_their_order() {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    for boxes in [true, false] {
        let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
        h.app.preferences.value_boxes_in_view = boxes;
        h.settle();
        let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
        let up = egui::Event::PointerButton {
            pos: egui::pos2(to[0] as f32, to[1] as f32),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        let pull = |h: &mut Harness| {
            pointer(h, from, None);
            pointer(h, from, Some(true));
            pointer(h, to, None);
            assert!((mm(h, "height") - 30.0).abs() < 1e-9, "boxes {boxes}: {}", size_text(h, "height"));
        };
        pull(&mut h);
        h.frame_with(vec![key(true), up.clone()]);
        h.frame_with(vec![key(false)]);
        h.settle();
        assert!(h.app.dialog.is_some(), "boxes {boxes}: Esc met the pull and the window stays");
        assert_eq!(size_text(&h, "height"), "20", "boxes {boxes}");
        // The arrow is free again.
        pull(&mut h);
        h.frame_with(vec![up, key(true)]);
        assert_eq!(h.app.dialog.as_ref().map(|_| mm(&h, "height")), Some(30.0), "boxes {boxes}: the pull had ended");
        h.frame_with(vec![key(false)]);
        h.settle();
        assert!(h.app.dialog.is_none(), "boxes {boxes}: Esc after it closes the window");
        assert!(h.app.session.doc.features.is_empty());
    }
}

/// Of every shape: Esc puts the size back, and what is pulled then goes with one Undo.
#[test]
fn every_shapes_pull_goes_back_with_escape_and_its_window_with_one_undo() {
    for (cmd, key, wall, to, was, is) in SHAPES {
        let mut h = sized(cmd, &[]);
        // A round shape's walls are given to the right of the view, where its arrows stand.
        let right = h.app.cam.basis().0;
        let on = |p: [f64; 3]| if matches!(cmd, "solid.box" | "solid.wedge") { p } else { [right.x * p[0], right.y * p[0], p[2]] };
        let (wall, to) = (on(wall), on(to));
        let (from, away) = pull_points(&mut h, key, wall, to);
        pointer(&mut h, from, None);
        pointer(&mut h, from, Some(true));
        pointer(&mut h, away, None);
        assert_eq!(mm(&h, key), is, "{cmd}: pulled");
        escape(&mut h);
        pointer(&mut h, away, Some(false));
        h.settle();
        assert_eq!(mm(&h, key), was, "{cmd}: put back");
        pull(&mut h, key, wall, to);
        assert_eq!(mm(&h, key), is, "{cmd}: pulled again");
        ok(&mut h);
        assert_eq!(h.app.session.doc.features.len(), 1, "{cmd}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.features.is_empty(), "{cmd}: the window is one step");
    }
}

/// A wall of each shape as its window opens, by the size it moves: where it is and where it is
/// pulled, and the size (mm) before and after.
type Pull = (&'static str, &'static str, [f64; 3], [f64; 3], f64, f64);
const SHAPES: [Pull; 7] = [
    ("solid.box", "height", [10.0, 10.0, 20.0], [10.0, 10.0, 30.0], 20.0, 30.0),
    ("solid.cylinder", "height", [0.0, 0.0, 20.0], [0.0, 0.0, 30.0], 20.0, 30.0),
    ("solid.cone", "height", [0.0, 0.0, 20.0], [0.0, 0.0, 30.0], 20.0, 30.0),
    ("solid.sphere", "diameter", [10.0, 0.0, 0.0], [15.0, 0.0, 0.0], 20.0, 30.0),
    ("solid.torus", "minor", [20.0, 0.0, 5.0], [20.0, 0.0, 8.0], 5.0, 8.0),
    ("solid.wedge", "top_z_max", [10.0, 20.0, 0.0], [10.0, 20.0, 10.0], 0.0, 10.0),
    ("solid.coil", "pitch", [0.0, 0.0, 32.0], [0.0, 0.0, 40.0], 8.0, 10.0),
];

/// An active component that is placed turned: it takes its point (x, y, z) to (x, -z, y + 10).
fn turned_component() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 10]})).unwrap();
    h
}

/// A new shape without a place is made at the origin of the active component, along its axes: its
/// arrows stand there while its window is open.
#[test]
fn the_arrows_of_a_new_shape_in_a_turned_component_stand_where_it_is_made() {
    for (cmd, key) in [
        ("solid.box", "height"),
        ("solid.cylinder", "height"),
        ("solid.cone", "height"),
        ("solid.sphere", "diameter"),
        ("solid.torus", "major"),
        ("solid.wedge", "length"),
        ("solid.coil", "diameter"),
    ] {
        let mut h = turned_component();
        start(&mut h, cmd);
        h.settle();
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("its window"), &|_, _| Some(Vec3::X));
        let size = sizes.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{cmd} {key}: {sizes:?}")).clone();
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        let inside = |p: Vec3| {
            [(p.x, low.x, high.x), (p.y, low.y, high.y), (p.z, low.z, high.z)].iter().all(|(v, lo, hi)| (lo - 1e-3..=hi + 1e-3).contains(v))
        };
        let at = size.wall.at(size.mm.expect("a number"));
        assert!(inside(at) && !inside(at + size.wall.dir * 0.01), "{cmd} {key}: {at:?} in {low:?} {high:?}");
    }
}

/// A direction typed for a new coil turns it about the place it has without one, the origin of the
/// active component: its arrows stay on it, however the direction is written.
#[test]
fn a_new_coils_arrows_stay_on_it_when_its_direction_is_typed_in_a_turned_component() {
    let down = Vec3::new(0.0, -1.0, 0.0);
    for (typed, way) in [
        (json!("Z"), Vec3::Z),
        (json!("x"), Vec3::X),
        (json!(" Y "), Vec3::Y),
        (json!([0, 0, 2]), Vec3::Z),
        (json!([0, "-1", 0]), down),
        (json!({"x": 0, "y": "-1", "z": 0}), down),
    ] {
        let mut h = turned_component();
        start(&mut h, "solid.coil");
        for (key, text) in [("diameter", "40"), ("revolutions", "4"), ("pitch", "8"), ("section_size", "3")] {
            set_size(&mut h, key, text);
        }
        h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), typed.clone());
        h.settle();
        let side = if way == Vec3::X { Vec3::Y } else { Vec3::X };
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("its window"), &|_, _| Some(side));
        let wall = |key: &str| {
            let size = sizes.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{typed} {key}: {sizes:?}"));
            size.wall.at(size.mm.expect("a number"))
        };
        let (end, out) = (wall("pitch"), wall("diameter"));
        let origin = Vec3::new(0.0, 0.0, 10.0);
        assert!(end.dist(origin + way * 32.0) < 1e-9 && out.dist(origin + way * 16.0 + side * 21.5) < 1e-9, "{typed}: {end:?} {out:?}");
        // The coil is made there: its wire reaches half its size past the last turn's middle.
        ok(&mut h);
        let (_, low, high) = measured(&mut h);
        let reach = |dir: Vec3| low.dot(dir).max(high.dot(dir));
        assert!((reach(way) - end.dot(way) - 1.5).abs() < 0.1 && (reach(side) - out.dot(side)).abs() < 0.1, "{typed}: {low:?} {high:?}");
    }
    // A name that no axis has places no coil, so it has no arrows either.
    let mut h = sized("solid.coil", &[]);
    h.app.dialog.as_mut().unwrap().extra.insert("axis".into(), json!("Nowhere"));
    h.settle();
    assert!(arrows(&mut h).is_empty());
}

/// An end cut square to a steep wire reaches less along the axis than the section is wide. An
/// overall height counts that reach, as the command does: the arrow stands on the wire's end, and
/// goes down to coils lower than the section is wide.
#[test]
fn the_overall_height_of_a_coil_with_square_ends_is_pulled_at_the_end_of_its_wire() {
    let coil = |section: &str, position: &str, height: f64| {
        json!({"diameter": 40, "height": height, "pitch": 120, "section": section, "section_size": 4, "section_position": position,
            "end_cut": "square", "height_measure": "overall"})
    };
    let edited = |params: serde_json::Value| {
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        if params.get("axis").is_some() {
            h.app.run("solid.cylinder", json!({"diameter": 40, "height": 10, "body_name": "Shaft"})).unwrap();
        }
        let made = h.app.run("solid.coil", params).unwrap_or_else(|e| panic!("{e}"));
        let name = made["name"].as_str().unwrap().to_string();
        let (_, low, high) = measured(&mut h);
        h.settle();
        look(&mut h);
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.settle();
        (h, low, high)
    };
    let height = |h: &Harness| {
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("Edit Feature"), &|_, _| Some(Vec3::X));
        sizes.into_iter().find(|s| s.key == "coil_height")
    };
    // One of them takes its diameter from the wall it winds round.
    let mut round_a_shaft = coil("square", "center", 40.0);
    round_a_shaft.as_object_mut().unwrap().remove("diameter");
    round_a_shaft["axis"] = json!({"face": [20, 0, 5], "body": "Shaft"});
    round_a_shaft["operation"] = json!("new");
    let mut shapes = vec![("the shaft's diameter".to_string(), round_a_shaft)];
    for section in ["square", "triangle"] {
        for position in ["inside", "center", "outside"] {
            shapes.push((format!("{section} {position}"), coil(section, position, 40.0)));
        }
    }
    for (what, params) in shapes {
        let (h, low, high) = edited(params);
        let size = height(&h).unwrap_or_else(|| panic!("{what}: no height"));
        assert!((high.z - low.z - 40.0).abs() < 1e-6, "{what}: {low:?} {high:?}");
        let (foot, top) = (size.wall.at(0.0).z, size.wall.at(40.0).z);
        assert!((foot - low.z).abs() < 1e-6 && (top - high.z).abs() < 1e-6, "{what}: {foot} to {top}, built {low:?} {high:?}");
    }

    // 4 · 40 π / √((40 π)² + 120²) is 2.893: the wire's reach at an end.
    let (mut h, _, high) = edited(coil("square", "center", 40.0));
    let range = height(&h).expect("the height").range;
    assert_eq!(range.hold(3.5, 0.1), (3.5, false));
    assert!((range.hold(0.0, 0.0).0 - 2.893).abs() < 1e-3, "{range:?}");
    pull(&mut h, "height", [0.0, 0.0, high.z], [0.0, 0.0, -20.0]);
    let short = mm(&h, "coil_height");
    assert!(short > 2.893 && short < 4.0, "{short}");
    ok(&mut h);
    let (_, low, high) = measured(&mut h);
    assert!((high.z - low.z - short).abs() < 1e-6, "{short}: {low:?} {high:?}");
    // With square ends the command wants the pitch beside this height: by its revolutions there is
    // no such coil, and no arrow for it.
    let (mut h, ..) = edited(coil("square", "center", 40.0));
    h.app.dialog.as_mut().unwrap().extra.insert("size_by".into(), json!("height_revolutions"));
    h.settle();
    assert!(arrows(&mut h).is_empty());
}

/// In a component that is placed turned every shape lies turned, and so do its walls and arrows.
#[test]
fn the_arrows_of_every_shape_in_a_turned_component_stand_on_its_walls() {
    let placed = |p: [f64; 3]| [p[0], -p[2], p[1] + 10.0];
    for (cmd, params, key, wall, dir) in TURNED {
        let mut h = turned_component();
        let params: serde_json::Value = serde_json::from_str(params).unwrap();
        let made = h.app.run(cmd, params).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        let name = made["name"].as_str().unwrap().to_string();
        h.settle();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.settle();
        let sizes = super::sizes::sizes(&h.app, h.app.dialog.as_ref().expect("Edit Feature"), &|_, _| Some(Vec3::X));
        let size = sizes.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{cmd} {key}: {sizes:?}"));
        let at = size.wall.at(size.mm.expect("a number"));
        let way = Vec3::new(dir[0], -dir[2], dir[1]);
        assert!(near(at, placed(wall), 1e-6) && size.wall.dir.dist(way) < 1e-9, "{cmd} {key}: {size:?}");
    }
}

/// A shape made with no place, so at its component's origin and along its axes, and a wall there
/// with the way its arrow points.
type Turned = (&'static str, &'static str, &'static str, [f64; 3], [f64; 3]);
const TURNED: [Turned; 12] = [
    ("solid.box", r#"{"length": 40, "width": 30, "height": 20}"#, "height", [20.0, 15.0, 20.0], [0.0, 0.0, 1.0]),
    ("solid.cylinder", r#"{"radius": 10, "height": 30}"#, "height", [0.0, 0.0, 30.0], [0.0, 0.0, 1.0]),
    ("solid.cone", r#"{"radius": 10, "top_radius": 4, "height": 30}"#, "height", [0.0, 0.0, 30.0], [0.0, 0.0, 1.0]),
    ("solid.sphere", r#"{"center": [5, 0, 10], "diameter": 20}"#, "diameter", [15.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ("solid.torus", r#"{"major": 20, "minor": 5}"#, "minor", [20.0, 0.0, 5.0], [0.0, 0.0, 1.0]),
    ("solid.torus", r#"{"major": 20, "minor": 5}"#, "major", [25.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ("solid.wedge", WEDGE, "width", [25.0, 30.0, 6.0], [0.0, 1.0, 0.0]),
    ("solid.wedge", WEDGE, "top_x_min", [10.0, 30.0, 6.0], [-1.0, 0.0, 0.0]),
    ("solid.wedge", WEDGE, "top_z_max", [25.0, 30.0, 8.0], [0.0, 0.0, 1.0]),
    ("solid.coil", COIL, "pitch", [0.0, 0.0, 32.0], [0.0, 0.0, 1.0]),
    ("solid.coil", COIL_PLACED, "pitch", [0.0, 5.0, 32.0], [0.0, 0.0, 1.0]),
    // The section outside the diameter: the wall is past it.
    ("solid.coil", COIL, "diameter", [23.0, 0.0, 16.0], [1.0, 0.0, 0.0]),
];
const COIL: &str = r#"{"diameter": 40, "revolutions": 4, "pitch": 8, "section_size": 3, "section_position": "outside"}"#;
/// Placed in the world, along the component's own Z there.
const COIL_PLACED: &str =
    r#"{"diameter": 40, "revolutions": 4, "pitch": 8, "section_size": 3, "base": [0, 0, 15], "axis": {"x": 0, "y": -1, "z": 0}}"#;
const WEDGE: &str = r#"{"length": 40, "width": 30, "height": 20, "top_x_min": 10, "top_x_max": 40, "top_z_min": 4, "top_z_max": 8}"#;

/// Where walls lie close together no arrow covers another: each is taken at its tip and moves its
/// own size alone.
#[test]
fn every_arrow_of_a_small_shape_can_be_taken() {
    for (cmd, count, fields) in SMALL {
        let mut h = sized(cmd, fields);
        h.call("ui.camera", json!({"distance": 400}));
        h.settle();
        let names = arrows(&mut h);
        assert_eq!(names.len(), count, "{cmd}: {names:?}");
        let tip = |name: &str| crate::scenario::handle_at(&format!("size:{name}")).expect("the arrow");
        for (i, a) in names.iter().enumerate() {
            assert!(names[..i].iter().all(|b| tip(a).distance(tip(b)) > 16.0), "{cmd}: {a} at {:?} of {names:?}", tip(a));
        }
        for name in names {
            let before: Vec<String> = fields.iter().map(|(key, _)| size_text(&h, key)).collect();
            let from = tip(&name);
            for by in [[30.0, -30.0], [30.0, 30.0]] {
                let to = [f64::from(from.x) + by[0], f64::from(from.y) + by[1]];
                h.step(&json!({"drag": [[from.x, from.y], to], "ctrl": true})).unwrap();
                h.settle();
                let changed: Vec<&str> =
                    fields.iter().zip(&before).filter(|((key, _), was)| size_text(&h, key) != **was).map(|((key, _), _)| *key).collect();
                for (key, text) in fields {
                    set_size(&mut h, key, text);
                }
                h.settle();
                assert!(changed.iter().all(|key| *key == name), "{cmd}: {name} changed {changed:?}");
                if !changed.is_empty() {
                    break;
                }
                assert!(by[1] < 0.0, "{cmd}: {name} did not follow");
            }
        }
    }
}

type Small = (&'static str, usize, &'static [(&'static str, &'static str)]);
const SMALL: [Small; 4] = [
    ("solid.cone", 3, &[("diameter", "4"), ("top_diameter", "2"), ("height", "2")]),
    ("solid.torus", 2, &[("major", "3"), ("minor", "1")]),
    ("solid.coil", 2, &[("diameter", "4"), ("pitch", "0.5"), ("section_size", "0.3")]),
    (
        "solid.wedge",
        7,
        &[("length", "4"), ("width", "3"), ("height", "2"), ("top_x_min", "1"), ("top_x_max", "3"), ("top_z_min", "0.5"), ("top_z_max", "1.5")],
    ),
];

/// The size pulled last has its value beside the arrow: read while it is pulled, typed over after.
#[test]
fn the_pulled_size_is_shown_and_typed_beside_its_arrow() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    let field = egui::Id::unique("sc_canvas_value");
    assert!(h.ctx.read_response(field).is_none(), "nothing pulled yet: the view stays clear");
    let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 30.0]);
    pointer(&mut h, from, None);
    pointer(&mut h, from, Some(true));
    pointer(&mut h, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], None);
    pointer(&mut h, to, None);
    let shown = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value beside the arrow");
    let tip = crate::scenario::handle_at("size:height").expect("the arrow");
    assert!(!shown.contains(tip) && shown.distance_to_pos(tip) < 60.0, "{shown:?} {tip:?}");
    pointer(&mut h, to, Some(false));
    h.settle();
    assert!(h.ctx.memory(|m| m.has_focus(field)), "a number typed now is the size's");
    h.step(&json!({"text": "45"})).unwrap();
    h.settle();
    assert_eq!(mm(&h, "height"), 45.0);
    let typed = crate::scenario::handle_at("size:height").expect("the arrow follows the number");
    assert!(typed.y < tip.y, "{typed:?} {tip:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert!((measured(&mut h).0 - 54_000.0).abs() < 1e-3);
}

/// Without Ctrl/Cmd a pull lands on the grid's step, as Extrude's arrow does; with it, anywhere.
/// It never reaches zero.
#[test]
fn a_pull_snaps_and_stops_above_zero() {
    let mut h = sized("solid.box", &[("length", "40"), ("width", "30"), ("height", "20")]);
    let step = crate::canvas::snap_step(h.app.cam.half_height(), solidcraft_engine::view::GridDrawContext::default());
    let off = step * 2.3;
    let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, 20.0 + off]);
    h.step(&json!({"drag": [from, to]})).unwrap();
    h.settle();
    let snapped = mm(&h, "height");
    assert!((snapped / step - (snapped / step).round()).abs() < 1e-6, "{snapped} on {step}");
    set_size(&mut h, "height", "20");
    h.settle();
    h.step(&json!({"drag": [from, to], "ctrl": true})).unwrap();
    h.settle();
    let free = mm(&h, "height");
    assert!((free - 20.0 - off).abs() < 0.2 * step && (free - snapped).abs() > 1e-6, "{free}, asked {}", 20.0 + off);
    for ctrl in [false, true] {
        set_size(&mut h, "height", "20");
        h.settle();
        let (from, to) = pull_points(&mut h, "height", [20.0, 15.0, 20.0], [20.0, 15.0, -40.0]);
        h.step(&json!({"drag": [from, to], "ctrl": ctrl})).unwrap();
        h.settle();
        assert!(mm(&h, "height") > 0.0, "{}", size_text(&h, "height"));
    }
}

/// Seen from above the height's arrow points at the viewer: it is not drawn, and the others are.
#[test]
fn an_arrow_pointing_at_the_viewer_is_not_drawn() {
    let mut h = sized("solid.box", &[]);
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    assert_eq!(arrows(&mut h), ["length", "width"]);
    let mut h = sized("solid.cylinder", &[]);
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    assert_eq!(arrows(&mut h), ["diameter"]);
}

/// The arrows follow the shape's own axes: a tilted cylinder, and a box in a component that is
/// placed turned, whose saved numbers are the component's.
#[test]
fn the_arrows_of_a_tilted_cylinder_and_a_turned_box_follow_the_shape() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let made = h.app.run("solid.cylinder", json!({"diameter": 20, "height": 30, "base": [5, 0, 0], "axis": [0.6, 0, 0.8]})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    h.settle();
    look(&mut h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    pull(&mut h, "height", [23.0, 0.0, 24.0], [29.0, 0.0, 32.0]);
    assert!((mm(&h, "height") - 40.0).abs() < 1e-9, "{}", size_text(&h, "height"));
    ok(&mut h);
    let f = h.app.session.doc.find_feature(&name).expect("the cylinder");
    let FeatureKind::Cylinder { base, axis, .. } = &f.kind else { panic!("a Cylinder: {:?}", f.kind) };
    assert!(near(point(&h, base), [5.0, 0.0, 0.0], 1e-9));
    assert!(near(point(&h, axis), [0.6, 0.0, 0.8], 1e-12));

    // The component takes its point (x, y, z) to (20 - y, x, z).
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [0, -1, 0, 20, 1, 0, 0, 0, 0, 0, 1, 0]})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let (name, kind) = last(&h);
    let FeatureKind::Box { corner, turn, .. } = &kind else { panic!("a Box: {kind:?}") };
    let saved = (point(&h, corner), *turn);
    let (_, low, high) = measured(&mut h);
    h.settle();
    look(&mut h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let dialog = h.app.dialog.as_ref().expect("Edit Feature");
    let sizes = super::sizes::sizes(&h.app, dialog, &|_, _| Some(Vec3::X));
    // Each wall is a side of the box where it stands in the world.
    for s in &sizes {
        let wall = s.wall.at(s.mm.expect("a number"));
        let inside = |p: Vec3| {
            [(p.x, low.x, high.x), (p.y, low.y, high.y), (p.z, low.z, high.z)].iter().all(|(v, lo, hi)| (lo - 1e-6..=hi + 1e-6).contains(v))
        };
        assert!(inside(wall) && !inside(wall + s.wall.dir * 0.01) && inside(s.wall.base), "{}: {wall:?} in {low:?} {high:?}", s.key);
    }
    let length = sizes[0].clone();
    let end = length.wall.at(40.0);
    let to = length.wall.at(50.0);
    pull(&mut h, "length", [end.x, end.y, end.z], [to.x, to.y, to.z]);
    ok(&mut h);
    let f = h.app.session.doc.find_feature(&name).expect("the box");
    let FeatureKind::Box { corner, length, turn, .. } = &f.kind else { panic!("a Box: {:?}", f.kind) };
    assert_eq!((point(&h, corner), *turn, value(&h, length)), (saved.0, saved.1, 50.0));
}

/// Edit Feature finds a cylinder on its face in a component that is placed elsewhere: its arrows
/// stand at the cylinder in the world, not at the numbers its component saved.
#[test]
fn the_arrows_of_a_cylinder_on_a_face_of_a_moved_component_stand_at_the_cylinder() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name": "A", "grounded": false, "activate": true})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "to_matrix": [1, 0, 0, 100, 0, 1, 0, 50, 0, 0, 1, 7]})).unwrap();
    h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [70, 20, 7]})).unwrap();
    let made = h.app.run("solid.cylinder", json!({"diameter": 20, "height": 30, "base": [100, 50, 12], "operation": "new"})).unwrap();
    let name = made["name"].as_str().unwrap().to_string();
    let f = h.app.session.doc.find_feature(&name).expect("the cylinder");
    let FeatureKind::Cylinder { base, .. } = &f.kind else { panic!("a Cylinder: {:?}", f.kind) };
    assert!(near(point(&h, base), [0.0, 0.0, 5.0], 1e-9), "saved in the component: {base:?}");
    h.settle();
    look(&mut h);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    let dialog = h.app.dialog.as_ref().expect("Edit Feature");
    assert!(!dialog.inputs[0].items.is_empty(), "on its face");
    let sizes = super::sizes::sizes(&h.app, dialog, &|_, _| Some(Vec3::X));
    let height = sizes.iter().find(|s| s.key == "height").expect("the height");
    assert!(near(height.wall.base, [100.0, 50.0, 12.0], 1e-6), "{:?}", height.wall);
}

/// On a window of 1280 × 720 and of 960 × 600 the arrows and the value stay off the command's
/// window and the placement marker, and the marker still takes its own drag.
#[test]
fn size_arrows_leave_the_window_and_the_marker_alone() {
    for (w, tall) in [(1280, 720), (960, 600)] {
        for (cmd, key) in [
            ("solid.box", "length"),
            ("solid.cylinder", "height"),
            ("solid.sphere", "diameter"),
            ("solid.cone", "height"),
            ("solid.torus", "major"),
            ("solid.wedge", "length"),
            ("solid.coil", "pitch"),
        ] {
            let mut h = sized(cmd, &[]);
            h.app.preferences.placement_handles = true;
            h.step(&json!({"call": "ui.resize", "params": {"width": w, "height": tall}})).unwrap();
            look(&mut h);
            let tip = h.at(&json!({"handle": format!("size:{key}")})).unwrap();
            h.step(&json!({"drag": [tip, [tip[0] + 9.0, tip[1] - 9.0]]})).unwrap();
            h.settle();
            let window = h.app.viewport.dialog_rect.expect("the command's window");
            let shown = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value");
            let marker = crate::scenario::handle_at("primitive:position").expect("the marker");
            assert!(!shown.intersects(window) && !shown.contains(marker), "{cmd} at {w}: {shown:?} on {window:?} or {marker:?}");
            for name in arrows(&mut h) {
                let tip = crate::scenario::handle_at(&format!("size:{name}")).expect("the arrow");
                assert!(tip.distance(marker) > super::super::look::MARKER_CLEAR, "{cmd} at {w}: {name} {tip:?} on the marker {marker:?}");
            }
            assert!(super::super::drawn_at(marker), "a press on the marker is the marker's");
        }
    }
}

/// A click where an arrow stands picks what is under it, as where the size is a formula and has no
/// arrow: the cylinder's Face takes the place clicked.
#[test]
fn a_click_on_a_size_arrow_still_picks_under_it() {
    let place = |diameter: &str, click: Option<[f64; 2]>| {
        let mut h = plate();
        h.app.preferences.placement_handles = false;
        start(&mut h, "solid.cylinder");
        set_size(&mut h, "diameter", diameter);
        h.settle();
        let at = click.unwrap_or_else(|| h.at(&json!({"handle": "size:diameter"})).expect("the arrow"));
        h.step(&json!({"click": at})).unwrap();
        h.settle();
        assert_eq!(size_text(&h, "diameter"), diameter);
        let Some(Kind::Primitive { at: Some((p, _)), .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("placed on the face") };
        (at, *p)
    };
    let (at, on_the_arrow) = place("20", None);
    let (_, without_one) = place("10 * 2", Some(at));
    assert!(on_the_arrow.dist(without_one) < 1e-6 && on_the_arrow.dist(Vec3::ZERO) > 5.0, "{on_the_arrow:?} {without_one:?}");
}
