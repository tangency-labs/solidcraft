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
    for cmd in ["solid.box", "solid.cone", "solid.wedge", "solid.prism", "solid.coil", "solid.cylinder", "solid.sphere", "solid.torus"] {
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
        ok(&mut h);
        let f = h.app.session.doc.find_feature(&name).expect("the cylinder");
        let FeatureKind::Cylinder { axis, references, .. } = &f.kind else { panic!("a Cylinder: {:?}", f.kind) };
        assert_eq!(axis.clone().map(|e| e.to_string()), ["0", "sin(t)", "cos(t)"], "strict {strict}");
        assert_eq!(references.len(), 1, "strict {strict}: {references:?}");
        assert!((references[0].edge.0.x + 25.0).abs() < 1e-6, "strict {strict}: the edge where it is now: {:?}", references[0].edge);
        assert_eq!(references[0].distance.to_string(), "30 mm", "strict {strict}");
    }
}
