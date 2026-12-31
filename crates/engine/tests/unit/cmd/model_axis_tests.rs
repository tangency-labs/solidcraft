//! An axis on an edge or round face of the model (`{edge|face: [x,y,z]}`): Revolve, Surface
//! Revolve, Circular Pattern and Plane at Angle turn about a circular edge's or a cylinder's
//! axis, and follow it when a parameter moves the cylinder.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use cad_values::{Plane, Vec3};
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;
use crate::view::construction_planes;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// A Ø10 × 10 shaft standing on XY at x = `cx` (a parameter, 40 mm).
fn shaft() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "cx", "expression": "40 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": ["cx", 0, 0], "radius": 5, "height": 10, "body_name": "Shaft"}));
    s
}

const SHAFT: f64 = PI * 25.0 * 10.0;

/// A 2 × 6 rectangle on XZ, x 46…48, z 2…8: 6 to 8 mm from the shaft's axis.
fn ring_profile(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [46, -2], "p1": [48, -8]}));
    run(s, "sketch.finish", json!({}));
}

/// Pappus: a 2 × 6 section whose centre is `r` from the axis, turned a full turn.
fn ring(r: f64) -> f64 {
    2.0 * PI * r * 12.0
}

#[test]
fn revolve_about_a_circular_edge_follows_the_cylinder() {
    let mut s = shaft();
    ring_profile(&mut s);
    // The shaft's top rim.
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": {"edge": [45, 0, 10]}, "operation": "new", "name": "Turn"}));
    assert!(rel(volume(&mut s), SHAFT + ring(7.0)) < 1e-4, "turned about the shaft's axis: {}", volume(&mut s));
    run(&mut s, "parameters.change", json!({"name": "cx", "expression": "40.5 mm"}));
    assert!(rel(volume(&mut s), SHAFT + ring(6.5)) < 1e-4, "follows the shaft: {}", volume(&mut s));
    // Saved and opened again it still follows.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(rel(volume(&mut reopened), volume(&mut s)) < 1e-9);
    run(&mut reopened, "parameters.change", json!({"name": "cx", "expression": "40 mm"}));
    assert!(rel(volume(&mut reopened), SHAFT + ring(7.0)) < 1e-4);
}

#[test]
fn revolve_about_a_cylinder_wall() {
    let mut s = shaft();
    ring_profile(&mut s);
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": {"face": [45, 0, 5]}, "operation": "new"}));
    assert!(rel(volume(&mut s), SHAFT + ring(7.0)) < 1e-4, "{}", volume(&mut s));
    let Some(solidcraft_doc::Feature { kind: solidcraft_doc::FeatureKind::Revolve { axis, .. }, .. }) = s.doc.features.last() else {
        panic!("no revolve")
    };
    assert!(matches!(axis, solidcraft_doc::AxisRef::Model { .. }), "kept as a reference: {axis:?}");
}

#[test]
fn surface_revolve_about_a_circular_edge() {
    let mut s = shaft();
    ring_profile(&mut s);
    run(&mut s, "surface.revolve", json!({"sketch": "Profile", "axis": {"edge": [45, 0, 0]}, "angle": "180 deg"}));
    run(&mut s, "parameters.change", json!({"name": "cx", "expression": "41 mm"}));
    let st = s.world_state().unwrap();
    // A half turn about x = 41: the far side of the profile ends up at x = 41 − 7 ± 1.
    let b = st.bodies.last().map(|b| b.mesh().bounds()).unwrap();
    assert!((b.min.x - (41.0 - 7.0)).abs() < 1e-3, "{b:?}");
    assert!((b.max.x - 48.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn circular_pattern_about_a_boss_wall_follows_the_boss() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "cx", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": ["cx", 100, 0], "radius": 10, "height": 20, "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.hole", json!({"position": [130, 100, 5], "diameter": 2, "name": "Hole"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Hole"], "axis": {"face": [110, 100, 10]}, "count": 4, "name": "Ring"}));
    let holes = |s: &Session, cx: f64, r: f64| {
        let st = s.world_state().unwrap();
        let body = &st.bodies[0].body;
        [(r, 0.0), (0.0, r), (-r, 0.0), (0.0, -r)]
            .iter()
            .all(|(dx, dy)| body.classify_point(Vec3::new(cx + dx, 100.0 + dy, 2.5)).unwrap() == solidcraft_kernel::PointClass::Outside)
    };
    assert!(holes(&s, 100.0, 30.0), "four holes round the boss");
    run(&mut s, "parameters.change", json!({"name": "cx", "expression": "90 mm"}));
    assert!(holes(&s, 90.0, 40.0), "the copies turn about the boss where it is now");
    let st = s.world_state().unwrap();
    assert_eq!(
        st.bodies[0].body.classify_point(Vec3::new(100.0, 130.0, 2.5)).unwrap(),
        solidcraft_kernel::PointClass::Inside,
        "not where the boss was"
    );
}

/// #33822: a circular pattern about a sketch line keeps a reference to that line, so changing a
/// parameter that moves the sketch line moves the pattern axis along with it, and saving and
/// reopening preserves the link.
#[test]
fn circular_pattern_about_a_sketch_line_follows_the_line() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "axis_x", "expression": "10 mm"}));
    // XZ plane: local x is +X, local y is -Z. A vertical line at local x = axis_x is parallel to Z
    // through (axis_x, 0, 0).
    let guide = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Guide"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -20]], "ids": ["l5"], "infer": false}));
    for end in ["l5.start", "l5.end"] {
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", end], "type": "horizontal", "value": "axis_x"}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [38, -2, 0], "length": 4, "width": 4, "height": 4, "body_name": "Lug"}));
    let id = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Lug"], "axis": {"sketch": guide, "curve": "l5"}, "count": 4, "name": "Ring"}))
        ["feature"]
        .as_u64()
        .unwrap();

    // The pattern stores the sketch curve reference, not fixed numbers.
    let saved_ref = match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Circular { axis_ref, .. }, .. } => axis_ref.clone(),
        other => panic!("expected circular pattern, got {other:?}"),
    };
    assert_eq!(saved_ref, Some(solidcraft_doc::construct::GeoRef::SketchCurve { sketch: guide, curve: "l5".into() }));

    // The lug's centre is (40, 0, 2). Four copies around (cx, 0, *) lie at radius r = 40 - cx.
    let has_ring = |s: &Session, cx: f64| {
        let r = 40.0 - cx;
        let st = s.world_state().unwrap();
        let expected = [Vec3::new(cx + r, 0.0, 2.0), Vec3::new(cx, r, 2.0), Vec3::new(cx - r, 0.0, 2.0), Vec3::new(cx, -r, 2.0)];
        expected.iter().all(|&pt| st.bodies.iter().any(|b| b.body.classify_point(pt).ok() == Some(solidcraft_kernel::PointClass::Inside)))
    };

    assert!(has_ring(&s, 10.0), "4 copies centred at x = 10");
    run(&mut s, "parameters.change", json!({"name": "axis_x", "expression": "25 mm"}));
    assert!(has_ring(&s, 25.0), "axis follows the sketch line to x = 25");

    // Saved and reopened, the pattern still follows the sketch line.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name": "axis_x", "expression": "5 mm"}));
    assert!(has_ring(&reopened, 5.0), "axis still follows after save/reopen");

    // Both sketch-by-name and saved `{type: "sketch_curve", ...}` forms work too.
    run(
        &mut reopened,
        "solid.pattern.circular",
        json!({"bodies": ["Lug"], "axis": {"sketch": "Guide", "curve": "l5"}, "count": 2, "name": "ByName"}),
    );
    run(
        &mut reopened,
        "solid.pattern.circular",
        json!({"bodies": ["Lug"], "axis": {"type": "sketch_curve", "sketch": guide, "curve": "l5"}, "count": 2, "name": "SavedForm"}),
    );
}

/// #33822: a circular pattern refuses sketch arcs/circles, missing curves/sketches, sketch points
/// and hostile sketch-axis payloads without changing the design.
#[test]
fn circular_pattern_refuses_non_line_sketch_curves_and_missing_curves() {
    let mut s = Session::default();
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sk"}))["sketch"].as_u64().unwrap();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 4, "width": 4, "height": 4, "body_name": "Lug"}));
    let before = s.doc.to_json();
    for (axis, says) in [
        (json!({"sketch": sk, "curve": arc}), "not a line"),
        (json!({"sketch": sk, "curve": "nope"}), "nope"),
        (json!({"sketch": 9999, "curve": "l1"}), "9999"),
        (json!({"sketch": sk, "point": "l1.start"}), "pick a straight or circular edge"),
        (json!({"type": "sketch_curve", "sketch": u64::MAX, "curve": "l1"}), "sketch"),
    ] {
        let err = s.execute("solid.pattern.circular", &json!({"bodies": ["Lug"], "axis": axis, "count": 3})).expect_err("refused").to_string();
        assert!(err.contains(says), "{axis}: {err}");
        assert_eq!(s.doc.to_json(), before, "{axis} left design unchanged");
    }
}

#[test]
fn plane_at_angle_about_a_cylinder_axis_follows_it() {
    let mut s = shaft();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": {"face": [45, 0, 5]}, "angle": "90 deg", "name": "Square"}));
    let plane = |s: &Session| construction_planes(s).into_iter().find(|p| p.1 == "Square").map(|p| p.2).unwrap();
    let pl = plane(&s);
    assert!(pl.normal().cross(Vec3::X).len() < 1e-9, "turned square to XZ about Z: {pl:?}");
    assert!(pl.height(Vec3::new(40.0, 0.0, 0.0)).abs() < 1e-6, "through the shaft's axis: {pl:?}");
    run(&mut s, "parameters.change", json!({"name": "cx", "expression": "25 mm"}));
    assert!(plane(&s).height(Vec3::new(25.0, 0.0, 0.0)).abs() < 1e-6, "follows the shaft");
}

#[test]
fn plane_at_angle_on_a_face_about_an_edge_follows_both() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "name": "Base"}));
    // The top face, turned 45° about its front edge (y = 0, along X).
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": {"face": [5, 5, 20]}, "axis": {"edge": [20, 0, 20]}, "angle": "45 deg", "name": "Slanted"}),
    );
    let feature = s.doc.find_feature("Slanted").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { base, line, .. } } = &feature.kind else {
        panic!("at_angle plane: {:?}", feature.kind)
    };
    assert!(matches!(base.as_ref(), solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }), "{base:?}");
    assert!(line.is_some(), "the edge is kept as a model reference");
    let plane = |s: &Session| construction_planes(s).into_iter().find(|p| p.1 == "Slanted").map(|p| p.2).unwrap();
    let half = 0.5_f64.sqrt();
    let pl = plane(&s);
    assert!(pl.height(Vec3::new(20.0, 0.0, 20.0)).abs() < 1e-6, "through the edge: {pl:?}");
    assert!((pl.normal().z.abs() - half).abs() < 1e-9 && pl.normal().x.abs() < 1e-9, "45° to the top: {pl:?}");
    // A taller box: the face and the edge both move up.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "30 mm"}));
    let pl = plane(&s);
    assert!(pl.height(Vec3::new(20.0, 0.0, 30.0)).abs() < 1e-6, "follows the edge: {pl:?}");
    assert!((pl.normal().z.abs() - half).abs() < 1e-9, "{pl:?}");
}

/// #20233: a body edge and an angle are enough. Without `base` the angle is measured from a flat
/// face along the edge, so the plane goes through the edge, and it follows the edge. An edge
/// no flat face runs along still asks for `base`.
#[test]
fn plane_at_angle_about_an_edge_needs_no_base() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "name": "Base"}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"edge": [20, 0, 20]}, "angle": "45 deg", "name": "Slanted"}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"edge": [20, 0, 20]}, "angle": "0 deg", "base": null, "name": "Flat"}));
    let feature = s.doc.find_feature("Slanted").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { base, .. } } = &feature.kind else {
        panic!("at_angle plane: {:?}", feature.kind)
    };
    assert!(matches!(base.as_ref(), solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }), "a face of the box: {base:?}");
    let plane = |s: &Session, name: &str| construction_planes(s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap();
    let half = 0.5_f64.sqrt();
    let pl = plane(&s, "Slanted");
    assert!(pl.height(Vec3::new(20.0, 0.0, 20.0)).abs() < 1e-6 && pl.height(Vec3::new(-20.0, 0.0, 20.0)).abs() < 1e-6, "through the edge: {pl:?}");
    let n = pl.normal();
    assert!(n.x.abs() < 1e-9 && (n.y.abs() - half).abs() < 1e-9 && (n.z.abs() - half).abs() < 1e-9, "45° to both faces at the edge: {pl:?}");
    // At 0° the plane is a face along the edge: the top or the front.
    let n = plane(&s, "Flat").normal();
    assert!((n.z.abs() - 1.0).abs() < 1e-9 || (n.y.abs() - 1.0).abs() < 1e-9, "{n:?}");
    // A taller box: the plane follows the edge up.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "30 mm"}));
    let pl = plane(&s, "Slanted");
    assert!(pl.height(Vec3::new(20.0, 0.0, 30.0)).abs() < 1e-6, "follows the edge: {pl:?}");
    let before = s.doc.features.len();
    // A circular edge: its flat cap is square to its axis, so nothing runs along it.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 60, 0]}));
    let err = s.execute("construct.plane.at_angle", &json!({"axis": {"edge": [5, 60, 10]}, "angle": "30 deg"})).unwrap_err().to_string();
    assert!(err.contains("no flat face runs along this edge"), "{err}");
    assert_eq!(s.doc.features.len(), before + 1, "only the cylinder was added");
}

#[test]
fn plane_at_angle_from_an_axis_alone_turns_from_xy_or_xz_and_contains_the_axis() {
    for (axis, angle, normal) in
        [("X", "90 deg", -Vec3::Y), ("Y", "-90 deg", -Vec3::X), ("Z", "0 deg", Plane::XZ.normal()), ("Z", "90 deg", -Vec3::X)]
    {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"axis": axis, "angle": angle, "name": "Slanted"}));
        let pl = slanted(&s);
        assert!(pl.normal().dist(normal) < 1e-9 && pl.height(Vec3::ZERO).abs() < 1e-9, "{axis} {angle}: {pl:?}");
    }
    for dir in [[1.0, 0.0, 1.0], [1e-7, 0.0, 1.0]] {
        let mut s = Session::default();
        let axis = json!({"origin": [3, 5, 7], "dir": dir});
        run(&mut s, "construct.plane.at_angle", json!({"base": null, "axis": axis, "angle": "32 deg", "name": "Slanted"}));
        let pl = slanted(&s);
        let at = Vec3::new(3.0, 5.0, 7.0);
        assert!(pl.height(at).abs() < 1e-9 && pl.height(at + Vec3::from(dir)).abs() < 1e-9, "{dir:?}: {pl:?}");
    }
}

#[test]
fn plane_at_angle_about_a_world_axis_in_a_rotated_part_uses_the_world_reference() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg", "translate": [5, 6, 7]}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": "Y", "angle": "0 deg", "name": "Slanted"}));
    let pl = slanted(&s);
    assert!(pl.normal().dist(Vec3::Z) < 1e-9 && pl.height(Vec3::ZERO).abs() < 1e-9, "{pl:?}");
}

/// #30164: a reversed plane made from an axis alone is edited as the plane it was made as: it
/// keeps the world reference it was made from, and only its normal is turned over.
#[test]
fn redefining_a_reversed_plane_from_an_axis_alone_keeps_the_reference_it_was_made_from() {
    for (reverse, normal) in [(false, Vec3::Z), (true, -Vec3::Z)] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 1, 0], "angle": "30 deg", "translate": [5, 6, 7]}));
        run(&mut s, "construct.plane.at_angle", json!({"axis": "Y", "angle": "0 deg", "reverse": reverse, "name": "Slanted"}));
        assert!(slanted(&s).normal().dist(normal) < 1e-9, "made, reverse {reverse}: {:?}", slanted(&s));
        let f = s.doc.features.iter().find(|f| f.name == "Slanted").unwrap();
        let solidcraft_doc::FeatureKind::ConstructionPlane { plane } = &f.kind else { panic!("a plane") };
        let solidcraft_doc::PlaneRef::AtAngle { axis_origin, axis_dir, .. } = plane.unreversed().0 else { panic!("a plane at an angle: {plane:?}") };
        let axis = json!({"origin": axis_origin, "dir": [axis_dir.x, axis_dir.y, axis_dir.z]});
        let params = json!({"axis": axis, "angle": "0 deg", "reverse": reverse});
        let id = f.id;
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "construct.plane.at_angle", "params": params}));
        let pl = slanted(&s);
        assert!(pl.normal().dist(normal) < 1e-9 && pl.height(Vec3::ZERO).abs() < 1e-9, "edited, reverse {reverse}: {pl:?}");
    }
}

#[test]
fn plane_at_angle_from_a_construction_axis_alone_follows_it_after_reopening() {
    let s = slanted_about_a_named_axis(Value::Null);
    assert!(slanted(&s).height(Vec3::new(20.0, 0.0, 20.0)).abs() < 1e-9);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    let pl = slanted(&reopened);
    for x in [0.0, 40.0] {
        assert!(pl.height(Vec3::new(x, 0.0, 50.0)).abs() < 1e-9, "{pl:?}");
    }
    assert!((pl.normal().z - 0.5_f64.sqrt()).abs() < 1e-9, "{pl:?}");
}

#[test]
fn plane_at_angle_reselects_the_reference_when_an_axis_turns_vertical_and_back() {
    let mut s = Session::default();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [3, 5, 7]}, "b": {"point": [23, 5, 7]}, "name": "Hinge"}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": "Hinge", "angle": "30 deg", "name": "Slanted"}));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let cos = 3.0_f64.sqrt() / 2.0;
    for (end, normal) in [([3.0, 5.0, 27.0], Vec3::new(-0.5, cos, 0.0)), ([23.0, 5.0, 7.0], Vec3::new(0.0, -0.5, cos))] {
        run(&mut reopened, "timeline.edit", json!({"feature": "Hinge", "set": {"def.b": {"type": "point", "p": end}}}));
        let pl = slanted(&reopened);
        assert!(pl.height(Vec3::new(3.0, 5.0, 7.0)).abs() < 1e-9 && pl.height(Vec3::from(end)).abs() < 1e-9, "{pl:?}");
        assert!(pl.normal().dist(normal) < 1e-9, "30° from the current reference: {pl:?}");
    }
}

#[test]
fn plane_at_angle_one_degree_from_vertical_still_starts_from_xy() {
    let mut s = Session::default();
    let tilt = 1.0_f64.to_radians();
    let axis = json!({"origin": [0, 0, 0], "dir": [tilt.det_sin(), 0, tilt.det_cos()]});
    run(&mut s, "construct.plane.at_angle", json!({"axis": axis, "angle": "0 deg", "name": "Slanted"}));
    assert!(slanted(&s).normal().dist(Vec3::new(-tilt.det_cos(), 0.0, tilt.det_sin())) < 1e-9);
}

/// A box `h` high with a construction axis "Rim" on its top front edge (y = 0, along X), and a
/// plane "Slanted" turned 45 degrees about that axis, with or without a reference plane.
fn slanted_about_a_named_axis(base: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "name": "Base"}));
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 0, 20]}, "name": "Rim"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": base, "axis": "Rim", "angle": "45 deg", "name": "Slanted"}));
    s
}

fn slanted(s: &Session) -> Plane {
    construction_planes(s).into_iter().find(|p| p.1 == "Slanted").map(|p| p.2).unwrap()
}

#[test]
fn plane_at_angle_about_a_named_axis_follows_the_axis() {
    let mut s = slanted_about_a_named_axis(json!({"face": [5, 5, 20]}));
    let feature = s.doc.find_feature("Slanted").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { line, .. } } = &feature.kind else {
        panic!("at_angle plane: {:?}", feature.kind)
    };
    let rim = s.doc.find_feature("Rim").unwrap().id;
    assert!(matches!(line.as_deref(), Some(solidcraft_doc::construct::GeoRef::Axis { feature }) if *feature == rim), "{line:?}");
    let half = 0.5_f64.sqrt();
    let pl = slanted(&s);
    assert!(pl.height(Vec3::new(0.0, 0.0, 20.0)).abs() < 1e-6, "through the rim: {pl:?}");
    assert!((pl.normal().z.abs() - half).abs() < 1e-9 && pl.normal().x.abs() < 1e-9, "45 degrees to the top: {pl:?}");
    // A taller box moves the edge, so the axis and the plane move with it.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    let pl = slanted(&s);
    assert!(pl.height(Vec3::new(0.0, 0.0, 50.0)).abs() < 1e-6, "follows the axis: {pl:?}");
    assert!(pl.height(Vec3::new(0.0, 0.0, 20.0)).abs() > 1.0, "not where it was: {pl:?}");
    assert!((pl.normal().z.abs() - half).abs() < 1e-9 && pl.normal().x.abs() < 1e-9, "{pl:?}");
    // Saved and opened again it still follows.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name": "h", "expression": "35 mm"}));
    assert!(slanted(&reopened).height(Vec3::new(0.0, 0.0, 35.0)).abs() < 1e-6);
}

#[test]
fn a_plane_at_angle_saved_with_a_fixed_axis_stays_fixed() {
    let s = slanted_about_a_named_axis(json!({"face": [5, 5, 20]}));
    // As older designs hold it: the axis as numbers only, no reference.
    let mut json: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut stripped = 0;
    if let Some(Value::Array(features)) = json.get_mut("features") {
        for f in features {
            if f.get("name").and_then(Value::as_str) != Some("Slanted") {
                continue;
            }
            if let Some(Value::Object(plane)) = f.get_mut("plane")
                && plane.remove("line").is_some()
            {
                stripped += 1;
            }
        }
    }
    assert_eq!(stripped, 1, "the reference is saved in the plane: {json}");
    let mut old = Session::new(solidcraft_doc::Document::from_json(&json.to_string()).unwrap());
    run(&mut old, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    let pl = slanted(&old);
    // Followed, the plane would pass through the moved rim (0, 0, 50); with the axis fixed at
    // z = 20 it turns about that line instead and misses it.
    assert!(pl.height(Vec3::new(0.0, 0.0, 50.0)).abs() > 1.0, "fixed where it was saved: {pl:?}");
    assert!((pl.normal().z.abs() - 0.5_f64.sqrt()).abs() < 1e-9, "still turned 45 degrees: {pl:?}");
}

#[test]
fn the_axis_keeps_its_turn_whichever_way_the_edge_runs() {
    // The top and bottom rims run opposite ways round the shaft; a quarter turn about either
    // lands in the same place.
    let quarter = |edge: [f64; 3]| {
        let mut s = shaft();
        ring_profile(&mut s);
        run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": {"edge": edge}, "angle": "90 deg", "operation": "new"}));
        let st = s.world_state().unwrap();
        st.bodies.last().map(|b| b.mesh().bounds()).unwrap()
    };
    let (top, bottom) = (quarter([45.0, 0.0, 10.0]), quarter([45.0, 0.0, 0.0]));
    assert!(top.min.dist(bottom.min) < 1e-6 && top.max.dist(bottom.max) < 1e-6, "{top:?} vs {bottom:?}");
}

/// A 40 x 30 x `h` box (h a parameter, 20 mm) at the origin.
fn tall_box() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Base"}));
    s
}

/// #17274: with no base, a sketch `axis` must be a line of a flat sketch; anything else, the options
/// that need a base, and a face alone are refused in plain words and leave the
/// design as it was.
#[test]
fn plane_at_angle_from_one_sketch_line_refuses_arcs_wires_faces_and_options_that_need_a_base() {
    let mut s = shaft();
    let flat = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}))["sketch"].as_u64().unwrap();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    let wire_sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wire"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    for (p, says) in [
        // A face, a 3D sketch line, a sketch arc and a curve that isn't there.
        (json!({"axis": {"face": [45, 0, 5]}, "angle": 10}), "`base` is required"),
        (json!({"axis": {"sketch": wire_sketch, "curve": wire}, "angle": 10}), "pick a line of a 2D sketch"),
        (json!({"axis": {"sketch": flat, "curve": arc}, "angle": 10}), "not a line"),
        (json!({"axis": {"sketch": flat, "curve": "nope"}, "angle": 10}), "nope"),
        // The options that turn about a base.
        (json!({"axis": "X", "angle": 10, "direction_only": true}), "`direction_only` needs `base`"),
        (json!({"axis": {"sketch": flat, "curve": "l"}, "angle": 10, "direction_only": true}), "`direction_only` needs `base`"),
        (json!({"axis": {"sketch": flat, "curve": "l"}, "angle": 10, "pivot": {"point": [0, 0, 0]}}), "`pivot` needs `base`"),
        (json!({"axis": {"sketch": flat, "curve": "l"}, "angle": "1 mm"}), "angle"),
    ] {
        let e = s.execute("construct.plane.at_angle", &p).expect_err("refused").to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{p} left the design as it was");
    }
}

/// #28545: a base plane turned about a sketch line keeps the line as its reference, as it keeps
/// an edge. The plane goes through the line (`through_axis`) and moves with it when a dimension
/// of the sketch changes; before, the line was saved as fixed numbers and the plane stayed.
#[test]
fn plane_at_angle_from_a_base_about_a_sketch_line_follows_the_line() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "10 mm"}));
    let guide = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [30, 10]], "ids": ["l"], "infer": false}));
    for end in ["l.start", "l.end"] {
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", end], "type": "vertical", "value": "d"}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": "XZ", "axis": {"sketch": guide, "curve": "l"}, "angle": "45 deg", "through_axis": true, "name": "Slanted"}),
    );
    let through = |s: &Session, y: f64| {
        let pl = slanted(s);
        assert!(
            pl.height(Vec3::new(5.0, y, 0.0)).abs() < 1e-6 && pl.height(Vec3::new(25.0, y, 0.0)).abs() < 1e-6,
            "through the line at y = {y}: {pl:?}"
        );
        assert!((pl.normal().y.abs() - 0.5_f64.sqrt()).abs() < 1e-9 && pl.normal().x.abs() < 1e-9, "turned 45 degrees from XZ: {pl:?}");
    };
    through(&s, 10.0);
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "25 mm"}));
    through(&s, 25.0);
    // Saved and opened again it still follows.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut again, "parameters.change", json!({"name": "d", "expression": "40 mm"}));
    through(&again, 40.0);
}

/// A line from the origin along the direction `A` on XY, and `Slanted` turned 30 degrees about it,
/// from XY or from the line alone.
fn slanted_about_a_turning_line(base: &Value, a: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": format!("{a} deg")}));
    let guide = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}))["sketch"].clone();
    run(&mut s, "sketch.line", json!({"points": [["0 mm", "0 mm"], ["20 mm*cos(A)", "20 mm*sin(A)"]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    let axis = json!({"sketch": guide, "curve": "l"});
    run(&mut s, "construct.plane.at_angle", json!({"base": base, "axis": axis, "angle": "30 deg", "name": "Slanted"}));
    s
}

/// `v` turned by `degrees` about Z.
fn turned_about_z(v: Vec3, degrees: f64) -> Vec3 {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    Vec3::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos, v.z)
}

/// #38476: a plane turned about a sketch line keeps its tilt as the line turns; before, it tilted to
/// the other side when the line's direction passed 135 degrees. The line turns about the origin in
/// its own plane, so the plane turns with it about Z, from wherever it was made: as the line is
/// drawn (at 134 degrees) or the other way (at 314). An edit that keeps the line keeps the side,
/// and so does the design opened again.
#[test]
fn a_plane_turned_about_a_sketch_line_keeps_its_tilt_as_the_line_turns() {
    for base in [json!("XY"), Value::Null] {
        for made in [134.0, 314.0] {
            let mut s = slanted_about_a_turning_line(&base, made);
            let first = slanted(&s).normal();
            let follows = |s: &mut Session, what: &str| {
                for a in [136.0, 200.0, 316.0, 40.0, made] {
                    run(s, "parameters.change", json!({"name": "A", "expression": format!("{a} deg")}));
                    let (normal, want) = (slanted(s).normal(), turned_about_z(first, a - made));
                    assert!(normal.dist(want) < 1e-9, "{what}, made at {made}, now {a} from {base}: {normal:?}, not {want:?}");
                }
            };
            follows(&mut s, "as made");
            let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            follows(&mut opened, "opened again");
            run(&mut s, "parameters.change", json!({"name": "A", "expression": format!("{} deg", made + 60.0)}));
            let feature = s.doc.find_feature("Slanted").unwrap().id;
            let sketch = s.doc.find_feature("Guide").unwrap().id;
            let params = json!({"base": base, "axis": {"sketch": sketch, "curve": "l"}, "angle": "30 deg"});
            run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "construct.plane.at_angle", "params": params}));
            follows(&mut s, "edited");
        }
    }
}

/// #38476: the side is the one the plane's own component gives, not the world: in a part turned half
/// round, a line along the part's X runs against the world's. A new plane there, and one saved
/// before that is only edited, stand where they stood.
#[test]
fn a_plane_turned_about_a_sketch_line_keeps_its_side_in_a_turned_part() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "180 deg", "translate": [5, 6, 7]}));
    let guide = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}))["sketch"].clone();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l"], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"base": "XY", "axis": {"sketch": guide, "curve": "l"}, "angle": "30 deg", "name": "Slanted"});
    run(&mut s, "construct.plane.at_angle", params.clone());
    let made = slanted(&s).normal();
    assert!((made.z.abs() - 30.0_f64.to_radians().det_cos()).abs() < 1e-9 && made.x.abs() < 1e-9, "tilted about the line: {made:?}");
    let mut older: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(without_along_line(&mut older), 1);
    let mut older = Session::new(solidcraft_doc::Document::from_json(&older.to_string()).unwrap());
    assert!(slanted(&older).normal().dist(made) < 1e-9, "a new plane stands where one without the side does");
    for s in [&mut s, &mut older] {
        let feature = s.doc.find_feature("Slanted").unwrap().id;
        run(s, "timeline.redefine", json!({"feature": feature, "command": "construct.plane.at_angle", "params": params}));
        assert!(slanted(s).normal().dist(made) < 1e-9, "edited: {:?}, not {made:?}", slanted(s));
    }
}

/// `v` without any `along_line`, as a design saved before #38476 is, and how many it had.
fn without_along_line(v: &mut Value) -> usize {
    match v {
        Value::Object(o) => usize::from(o.remove("along_line").is_some()) + o.values_mut().map(without_along_line).sum::<usize>(),
        Value::Array(a) => a.iter_mut().map(without_along_line).sum(),
        _ => 0,
    }
}

/// A design saved before #38476 names no side: it opens as it was saved, on the side the line's
/// direction gives (past 135 degrees, the one against the line as drawn). Editing the plane keeps
/// that side from then on.
#[test]
fn a_plane_turned_about_a_sketch_line_saved_before_opens_on_the_side_it_was_saved() {
    let s = slanted_about_a_turning_line(&json!("XY"), 134.0);
    let first = slanted(&s).normal();
    let json = s.doc.to_json();
    let mut older: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(without_along_line(&mut older), 1, "{json}");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&older.to_string()).unwrap());
    assert!(slanted(&s).normal().dist(first) < 1e-9);
    // Turned the other way about the line: the tilt from Z mirrored.
    let other = |a: f64| {
        let n = turned_about_z(first, a - 134.0);
        Vec3::new(-n.x, -n.y, n.z)
    };
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "136 deg"}));
    assert!(slanted(&s).normal().dist(other(136.0)) < 1e-9, "as 0.70.0 has it: {:?}", slanted(&s));
    let (feature, sketch) = (s.doc.find_feature("Slanted").unwrap().id, s.doc.find_feature("Guide").unwrap().id);
    let params = json!({"base": "XY", "axis": {"sketch": sketch, "curve": "l"}, "angle": "30 deg"});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "construct.plane.at_angle", "params": params}));
    for a in [136.0, 134.0, 40.0] {
        run(&mut s, "parameters.change", json!({"name": "A", "expression": format!("{a} deg")}));
        assert!(slanted(&s).normal().dist(other(a)) < 1e-9, "edited, now {a}: {:?}", slanted(&s));
    }
}

/// #17274: Plane at Angle from one line takes hostile lines, sketches, curves, bases and angles
/// without panicking: each call is refused and leaves the design as it was, or builds planes that
/// are all finite.
#[test]
fn plane_at_angle_from_one_line_survives_hostile_lines_and_angles() {
    let mut s = tall_box();
    let flat = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [10, 40]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    let line = json!({"sketch": flat, "curve": "l"});
    let mut calls = vec![
        json!({"axis": {"type": "sketch_curve", "sketch": u64::MAX, "curve": "l"}, "angle": 10}),
        json!({"axis": {"edge": [1e308, -1e308, 1e308]}, "angle": "1e300 deg"}),
        json!({"axis": {"type": "edge", "at": [20, 0, 20], "name": "nope"}, "angle": 10}),
    ];
    for v in crate::tests::hostile_values() {
        calls.push(json!({"axis": line, "angle": v}));
        calls.push(json!({"axis": {"edge": [20, 0, 20]}, "angle": v}));
        calls.push(json!({"axis": {"sketch": v, "curve": "l"}, "angle": 10}));
        calls.push(json!({"axis": {"sketch": flat, "curve": v}, "angle": 10}));
        calls.push(json!({"axis": {"type": "sketch_curve", "sketch": v, "curve": "l"}, "angle": 10}));
        calls.push(json!({"axis": {"edge": v}, "angle": 10}));
        calls.push(json!({"axis": v, "angle": 10}));
        calls.push(json!({"base": v, "axis": line, "angle": 10}));
    }
    let before = s.doc.to_json();
    for p in calls {
        let mut t = s.scratch();
        match t.execute("construct.plane.at_angle", &p) {
            Err(crate::EngineError::Internal(_, msg)) => panic!("{p} panicked: {msg}"),
            Err(_) => assert_eq!(t.doc.to_json(), before, "{p} left the design as it was"),
            Ok(_) => {
                for (_, name, plane) in construction_planes(&t) {
                    assert!(plane.origin.is_finite() && plane.normal().is_finite(), "{p}: {name} {plane:?}");
                }
            }
        }
    }
}

#[test]
fn hostile_model_axes_are_refused_without_panicking() {
    let mut s = shaft();
    ring_profile(&mut s);
    let before = s.doc.to_json();
    for axis in [
        json!({"edge": [1e9, 0, 0]}),
        json!({"face": [1e300, -1e300, 0]}),
        json!({"edge": "top"}),
        json!({"face": [45, 0]}),
        // The flat top: no axis.
        json!({"face": [40, 0, 10]}),
        // The shaft's axis doesn't lie in a sketch on XY.
    ] {
        for (cmd, p) in [
            ("solid.revolve", json!({"sketch": "Profile", "axis": axis})),
            ("surface.revolve", json!({"sketch": "Profile", "axis": axis})),
            ("solid.pattern.circular", json!({"bodies": ["Shaft"], "axis": axis, "count": 3})),
            ("construct.plane.at_angle", json!({"base": "XZ", "axis": axis, "angle": "10 deg"})),
        ] {
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
            assert_eq!(s.doc.to_json(), before, "{cmd} {p} left the design as it was");
        }
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [46, 2], "p1": [48, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.revolve", &json!({"sketch": "Flat", "axis": {"face": [45, 0, 5]}})).unwrap_err().to_string();
    assert!(e.contains("does not lie in the sketch plane"), "{e}");
}

/// An edge picked as an axis on a moved component is the edge at the pick, though another moved
/// component's edge lies at the same point before it is moved (#20492). A is moved 50 along X, B
/// (whose box starts 50 along X) 100: B's unmoved box is where A's moved one is.
#[test]
fn an_axis_picked_on_a_moved_component_is_the_edge_at_the_pick() {
    let mut s = Session::default();
    for (name, base, shift) in [("A", 0, 50), ("B", 50, 100)] {
        let c = run(&mut s, "component.create", json!({"name": name, "grounded": false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [base, 0, 0], "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let occurrence = s.doc.occurrence_of(c).unwrap().id;
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [shift, 0, 0]}));
    }
    let boxes = volume(&mut s);
    // A 2 × 1 section on XZ, x 54…56, z 0…1: its centre 5 from A's edge at x = 50, y = 0.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [54, 0], "p1": [56, -1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": {"edge": [50, 0, 1]}, "operation": "new", "name": "Turn", "body_name": "Turn"}));
    let turned = volume(&mut s) - boxes;
    assert!(rel(turned, 2.0 * PI * 5.0 * 2.0) < 1e-4, "turned about A's edge at x = 50, not B's: {turned}");
    // A circular pattern reads its axis the same way: a half turn about A's edge puts a 1 mm cube
    // 4 mm from it on the other side, 1 mm from B's moved box rather than 100.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [54, 0, 0], "body_name": "Cube"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": {"edge": [50, 0, 1]}, "count": 2, "name": "Copies"}));
    let st = s.world_state().unwrap();
    let copy = st
        .bodies
        .iter()
        .filter(|b| b.name.starts_with("Cube"))
        .find(|b| b.body.classify_point(Vec3::new(45.5, -0.5, 0.5)).unwrap() == solidcraft_kernel::PointClass::Inside);
    assert!(copy.is_some(), "the copy is turned about A's edge: {:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
}

/// Refs #2229: an offset plane hinged on a model edge follows a box-height edit.
#[test]
fn offset_plane_hinged_on_a_box_edge_splits_at_the_edited_height() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [20, 15, 20]}, "offset": 0, "name": "Plane1"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "Plane1", "axis": {"edge": [20, 0, 20]}, "angle": "-45 deg", "name": "Hinged"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": "Hinged"}));
    let check = |s: &mut Session, expected: [f64; 2]| {
        let measured = run(s, "inspect.measure", json!({}));
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 2, "{measured}");
        let mut volumes: Vec<f64> = bodies
            .iter()
            .map(|body| {
                assert_eq!(body["closed"], true, "{body}");
                body["volume_mm3"].as_f64().unwrap()
            })
            .collect();
        volumes.sort_by(f64::total_cmp);
        for (actual, expected) in volumes.iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-4, "{measured}");
        }
    };
    // The 45-degree wedge is length * height^2 / 2; the rest is box minus wedge.
    check(&mut s, [40.0 * 20.0 * 20.0 / 2.0, 40.0 * 30.0 * 20.0 - 8000.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Box", "set": {"height": "30"}}));
    // Height now equals width, giving two equal triangular prisms.
    check(&mut s, [40.0 * 30.0 * 30.0 / 2.0; 2]);
}

/// #32840: the form a design stores for a construction axis is taken back, on creating and on
/// redefining.
#[test]
fn plane_at_angle_takes_a_construction_axis_as_saved() {
    let mut s = Session::default();
    run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "XY"}));
    let axis = json!({"type": "axis", "feature": s.doc.features.last().unwrap().id});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": "45 deg", "name": "Turned"}));
    let id = s.doc.features.last().unwrap().id;
    let redefine = json!({"base": "XY", "axis": axis, "angle": "30 deg", "direction_only": false});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "construct.plane.at_angle", "params": redefine}));
    let plane = construction_planes(&s).into_iter().find(|p| p.1 == "Turned").map(|p| p.2).unwrap();
    assert!((plane.normal().dot(Vec3::Z).abs() - cad_geom::det::cos(PI / 6.0)).abs() < 1e-9, "turned 30 degrees: {plane:?}");
}

/// #39321's block: `len` (40 mm) long in X, 30 wide and 20 high, one corner at the origin. Its far
/// end, the face x = `len` and the edges round it, moves when the block is made 60 mm long.
fn growing_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block", "name": "Base"}));
    s
}

fn make_60_long(s: &mut Session) {
    run(s, "parameters.change", json!({"name": "len", "expression": "60 mm"}));
}

/// The upright edge of [`growing_block`] at x = 40, y = 0, or the same line in numbers, as a design
/// saved before straight edges were followed has it.
fn end_edge(followed: bool) -> Value {
    if followed { json!({"edge": [40, 0, 10]}) } else { json!({"origin": [40, 0, 0], "dir": [0, 0, 1]}) }
}

/// `s` again from its saved form.
fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

fn body_volume(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap().volume
}

#[test]
fn a_revolve_about_a_straight_edge_follows_the_edge() {
    for followed in [true, false] {
        let mut s = growing_block();
        ring_profile(&mut s);
        run(
            &mut s,
            "solid.revolve",
            json!({"sketch": "Profile", "axis": end_edge(followed), "operation": "new", "name": "Turn", "body_name": "Ring"}),
        );
        // The profile's middle, x = 47, is 7 mm from x = 40 and 13 mm from x = 60.
        assert!(rel(body_volume(&s, "Ring"), ring(7.0)) < 1e-4, "{}", body_volume(&s, "Ring"));
        let mut again = reopened(&s);
        for s in [&mut s, &mut again] {
            make_60_long(s);
            let want = ring(if followed { 13.0 } else { 7.0 });
            assert!(rel(body_volume(s, "Ring"), want) < 1e-4, "followed {followed}: {} against {want}", body_volume(s, "Ring"));
        }
    }
}

#[test]
fn a_surface_revolve_about_a_straight_edge_follows_the_edge() {
    for followed in [true, false] {
        let mut s = growing_block();
        ring_profile(&mut s);
        run(&mut s, "surface.revolve", json!({"sketch": "Profile", "axis": end_edge(followed), "angle": "180 deg"}));
        let ends = |s: &Session| {
            let st = s.world_state().unwrap();
            let b = st.bodies.last().map(|b| b.mesh().bounds()).unwrap();
            (b.min.x, b.max.x)
        };
        // A half turn takes the profile, x 46 to 48, to 2 · 40 − 48 = 32, or to 2 · 60 − 46 = 74.
        let (min, max) = ends(&s);
        assert!((min - 32.0).abs() < 1e-3 && (max - 48.0).abs() < 1e-3, "{min} {max}");
        make_60_long(&mut s);
        let (min, max) = ends(&s);
        let want = if followed { (46.0, 74.0) } else { (32.0, 48.0) };
        assert!((min - want.0).abs() < 1e-3 && (max - want.1).abs() < 1e-3, "followed {followed}: {min} {max}");
    }
}

#[test]
fn a_circular_pattern_about_a_straight_edge_follows_the_edge() {
    for followed in [true, false] {
        let mut s = growing_block();
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [44, -5, 0], "body_name": "Cube"}));
        run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": end_edge(followed), "count": 2, "name": "Copies"}));
        // A half turn takes the cube's middle (44.5, −4.5) to (2x − 44.5, 4.5): beside the 40 mm
        // block's end at 35.5, and 75.5 for x = 60.
        assert_eq!(cube_at(&s, Vec3::new(35.5, 4.5, 0.5)), 1);
        make_60_long(&mut s);
        assert_eq!(cube_at(&s, Vec3::new(75.5, 4.5, 0.5)), usize::from(followed), "followed {followed}");
        assert_eq!(cube_at(&s, Vec3::new(35.5, 4.5, 0.5)), usize::from(!followed), "followed {followed}");
    }
}

/// How many bodies called Cube, copies too, hold `at`.
fn cube_at(s: &Session, at: Vec3) -> usize {
    let st = s.world_state().unwrap();
    let cubes = st.bodies.iter().filter(|b| b.name.starts_with("Cube"));
    cubes.filter(|b| b.body.classify_point(at).unwrap() == solidcraft_kernel::PointClass::Inside).count()
}

#[test]
fn a_plane_at_angle_with_a_plane_follows_the_straight_edge_it_turns_about() {
    for followed in [true, false] {
        let mut s = growing_block();
        // Turned 45° from XY about the top edge of the far end, along Y.
        let axis = if followed { json!({"edge": [40, 15, 20]}) } else { json!({"origin": [40, 0, 20], "dir": [0, 1, 0]}) };
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": "45 deg", "through_axis": true, "name": "Slanted"}));
        let plane = |s: &Session| construction_planes(s).into_iter().find(|p| p.1 == "Slanted").map(|p| p.2).unwrap();
        assert!(plane(&s).height(Vec3::new(40.0, 7.0, 20.0)).abs() < 1e-6, "{:?}", plane(&s));
        make_60_long(&mut s);
        let x = if followed { 60.0 } else { 40.0 };
        let now = plane(&s);
        assert!(now.height(Vec3::new(x, 7.0, 20.0)).abs() < 1e-6, "followed {followed}: {now:?}");
        assert!((now.normal().z.abs() - 0.5_f64.sqrt()).abs() < 1e-9, "still 45°: {now:?}");
    }
}

/// A 10 × 5 section at x = 0, y 70 to 80, turned about Z towards +X until it meets the plane
/// x = `a`: a point at radius r turns asin(a / r), and r · asin(a / r) has the antiderivative
/// r² / 2 · asin(a / r) + a / 2 · sqrt(r² − a²).
fn turned_to_plane(a: f64) -> f64 {
    let part = |r: f64| r * r / 2.0 * (a / r).det_asin() + a / 2.0 * (r * r - a * a).sqrt();
    5.0 * (part(80.0) - part(70.0))
}

#[test]
fn a_revolve_to_a_flat_face_follows_the_face() {
    let mut s = growing_block();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Section"}));
    run(&mut s, "sketch.line", json!({"points": [[70, 0], [80, 0], [80, 5], [70, 5]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    // As the window sends the face it was picked on.
    let index = {
        let st = s.world_state().unwrap();
        let body = &st.body("Block").unwrap().body;
        let end = |i: &usize| {
            matches!(solidcraft_kernel::face_surface(body, *i), Some(solidcraft_kernel::FaceSurface::Plane { point, normal })
                if normal.x.abs() > 0.5 && (point.x - 40.0).abs() < 1e-9)
        };
        (0..6).find(end)
    };
    let to = json!({"face": [40, 15, 10], "body": "Block", "index": index.unwrap(), "path": []});
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, -1]});
    let turn = |s: &mut Session, to: &Value, body: &str| {
        run(s, "solid.revolve", json!({"sketch": "Section", "axis": axis, "to": to, "operation": "new", "name": body, "body_name": body}))
    };
    let made = turn(&mut s, &to, "Followed");
    assert!(made["note"].is_null() && made["warning"].is_null(), "the face is kept: {made}");
    // The point alone, as the window sent it before: a turn to the point, atan2(x, 15) from the
    // section, which has always moved with the face it was picked on.
    turn(&mut s, &json!([40, 15, 10]), "Older");
    let to_point = |x: f64| 5.0 * (6400.0 - 4900.0) / 2.0 * x.det_atan2(15.0);
    let check = |s: &Session, x: f64| {
        for (body, want) in [("Followed", turned_to_plane(x)), ("Older", to_point(x))] {
            assert!(rel(body_volume(s, body), want) < 1e-6, "{body} at {x}: {} against {want}", body_volume(s, body));
        }
    };
    check(&s, 40.0);
    let mut again = reopened(&s);
    for s in [&mut s, &mut again] {
        make_60_long(s);
        check(s, 60.0);
    }
}

/// The side y = 0 of the block, `len` long, drafted 5° about its far end: the side leans out
/// towards x = 0 when the plane it turns in is at `plane`, by tan 5° for each mm from it.
fn drafted_block(len: f64, plane: f64) -> f64 {
    let wedge = |from: f64| from * from / 2.0 * 20.0 * 5f64.to_radians().det_tan();
    len * 30.0 * 20.0 + wedge(plane) - wedge(len - plane)
}

#[test]
fn a_draft_follows_the_face_it_was_given_as_its_neutral_plane() {
    for followed in [true, false] {
        let mut s = growing_block();
        let neutral = if followed { json!({"face": [40, 15, 10]}) } else { json!({"origin": [40, 0, 0], "normal": [1, 0, 0]}) };
        run(&mut s, "solid.draft", json!({"faces": [[20, 0, 10]], "angle": "5 deg", "neutral": neutral, "name": "Lean"}));
        let want = drafted_block(40.0, 40.0);
        assert!(rel(volume(&mut s), want) < 1e-6, "{} against {want}", volume(&mut s));
        let mut again = reopened(&s);
        for s in [&mut s, &mut again] {
            make_60_long(s);
            let want = drafted_block(60.0, if followed { 60.0 } else { 40.0 });
            assert!(rel(volume(s), want) < 1e-6, "followed {followed}: {} against {want}", volume(s));
        }
    }
}

#[test]
fn a_parting_draft_follows_the_face_it_was_given_as_its_parting_plane() {
    // A 110 × 20 × 20 bar parted at x = `at`, its sides leaning in by tan 3° each way:
    // the integral of (20 − 2 d tan 3°)² over the distance d from the parting plane.
    let parted = |at: f64| {
        let t = 3f64.to_radians().det_tan();
        let half = |h: f64| 400.0 * h - 40.0 * t * h * h + 4.0 / 3.0 * t * t * h * h * h;
        half(at) + half(110.0 - at)
    };
    for followed in [true, false] {
        let mut s = growing_block();
        run(&mut s, "solid.box", json!({"length": 110, "width": 20, "height": 20, "corner": [0, 50, 0], "body_name": "Bar"}));
        let plane = if followed { json!({"face": [40, 15, 10]}) } else { json!({"origin": [40, 0, 0], "normal": [1, 0, 0]}) };
        run(&mut s, "solid.parting_draft", json!({"plane": plane, "angle": "3 deg", "method": "shrink", "body": "Bar", "name": "Parting"}));
        assert!(rel(body_volume(&s, "Bar"), parted(40.0)) < 1e-6, "{} against {}", body_volume(&s, "Bar"), parted(40.0));
        make_60_long(&mut s);
        let want = parted(if followed { 60.0 } else { 40.0 });
        assert!(rel(body_volume(&s, "Bar"), want) < 1e-6, "followed {followed}: {} against {want}", body_volume(&s, "Bar"));
    }
}

/// A 40 × 30 × 20 box with a corner at the origin, turned by `turn` (30°) about `axis`: its long
/// bottom edge points along (cos, sin, 0) of the turn when turned about Z.
fn turned_block(axis: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "30 deg"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "axis": axis, "angle": "turn"}));
    s
}

fn turn_to_75(s: &mut Session) {
    run(s, "parameters.change", json!({"name": "turn", "expression": "75 deg"}));
}

/// cos and sin of `degrees`.
fn cos_sin(degrees: f64) -> (f64, f64) {
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    (cos, sin)
}

/// `p` with the reference `line` as `key`, or without one as designs saved before have it.
fn with_line(mut p: Value, key: &str, line: &Value, followed: bool) -> Value {
    if followed {
        p[key] = line.clone();
    }
    p
}

/// The middle of the turned block's long bottom edge, along its direction at 30°.
fn long_edge() -> Value {
    let (cos, sin) = cos_sin(30.0);
    json!({"edge": [20.0 * cos, 20.0 * sin, 0]})
}

#[test]
fn a_rectangular_pattern_follows_the_edges_it_was_given_as_its_directions() {
    let (cos, sin) = cos_sin(30.0);
    for followed in [true, false] {
        let mut s = turned_block(json!([0, 0, 1]));
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0], "body_name": "Cube"}));
        // The way back along the first edge: the vector says which way, the edge along what.
        let p = json!({"bodies": ["Cube"], "dir1": [-cos, -sin, 0], "count1": 2, "spacing1": 20, "dir2": [-sin, cos, 0], "count2": 2, "spacing2": 30, "name": "Grid"});
        let p = with_line(p, "dir1_ref", &long_edge(), followed);
        let p = with_line(p, "dir2_ref", &json!({"edge": [-15.0 * sin, 15.0 * cos, 0]}), followed);
        run(&mut s, "solid.pattern.rectangular", p);
        let copies = |s: &Session, degrees: f64| {
            let (cos, sin) = cos_sin(degrees);
            let at = |i: f64, j: f64| Vec3::new(100.5 - 20.0 * i * cos - 30.0 * j * sin, 0.5 - 20.0 * i * sin + 30.0 * j * cos, 0.5);
            [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)].iter().map(|p| cube_at(s, *p)).sum::<usize>()
        };
        assert_eq!(copies(&s, 30.0), 4);
        let mut again = reopened(&s);
        for s in [&mut s, &mut again] {
            turn_to_75(s);
            assert_eq!(copies(s, if followed { 75.0 } else { 30.0 }), 4, "followed {followed}");
        }
    }
}

#[test]
fn a_sweep_follows_the_edge_it_was_given_as_its_direction() {
    let (cos, sin) = cos_sin(30.0);
    for (command, followed) in [("solid.sweep", true), ("solid.sweep", false), ("surface.sweep", true), ("surface.sweep", false)] {
        let mut s = turned_block(json!([0, 0, 1]));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        // A quarter turn of radius 40 from the origin along Z to (40, 0, 40) along X. The XZ
        // sketch's y runs down Z.
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [40, 0], "start": [0, 0], "end": [40, -40], "id": "bend"}));
        let bend = run(&mut s, "sketch.finish", json!({}));
        let path = s.doc.find_feature("P").unwrap().id;
        let curve = s.world_state().unwrap().sketch(path).unwrap().sketch.curves.first().map(|c| c.id.clone()).unwrap_or_else(|| panic!("{bend}"));
        let p = json!({"sketch": "Q", "path_sketch": "P", "path": [curve], "orientation": [cos, sin, 0], "name": "Bent", "body_name": "Bent"});
        run(&mut s, command, with_line(p, "orientation_ref", &long_edge(), followed));
        // The section keeps its angle to the direction as the path shows it. The direction, at a
        // from X, is at a in the plane of the start; seen along X at the end it is Y, which is at 90°
        // there. So the end has turned 90° − a, and a square of half side 5 turned by t reaches
        // 5 (cos t + sin t) along Y.
        let reach = |s: &Session| {
            let st = s.world_state().unwrap();
            let mesh =
                st.bodies.iter().rfind(|b| b.name.starts_with("Bent")).unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
            mesh.positions.iter().filter(|p| (p.x - 40.0).abs() < 1e-6).map(|p| p.y).fold(f64::MIN, f64::max)
        };
        let want = |a: f64| {
            let (cos, sin) = cos_sin(90.0 - a);
            5.0 * (cos + sin)
        };
        assert!((reach(&s) - want(30.0)).abs() < 1e-3, "{command}: {} against {}", reach(&s), want(30.0));
        turn_to_75(&mut s);
        let want = want(if followed { 75.0 } else { 30.0 });
        assert!((reach(&s) - want).abs() < 1e-3, "{command}, followed {followed}: {} against {want}", reach(&s));
    }
}

#[test]
fn a_ruled_surface_follows_the_edge_it_was_given_as_its_direction() {
    let (cos, sin) = cos_sin(30.0);
    for followed in [true, false] {
        let mut s = turned_block(json!([0, 0, 1]));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, -40, 0], "body_name": "Plate"}));
        let p = json!({"body": "Plate", "edges": [[10, -30, 5]], "distance": 10, "mode": "direction", "direction": [cos, sin, 0], "name": "Strip"});
        run(&mut s, "surface.ruled", with_line(p, "direction_ref", &long_edge(), followed));
        // A 20 mm edge along X moved 10 mm along a direction at a from it: 20 · 10 · sin a.
        let area = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().bodies.last().unwrap().body).unwrap().area;
        assert!(rel(area(&s), 200.0 * sin) < 1e-9, "{}", area(&s));
        turn_to_75(&mut s);
        let want = 200.0 * cos_sin(if followed { 75.0 } else { 30.0 }).1;
        assert!(rel(area(&s), want) < 1e-9, "followed {followed}: {} against {want}", area(&s));
    }
}

#[test]
fn a_split_face_follows_the_edge_it_was_given_as_its_direction() {
    let (cos, sin) = cos_sin(30.0);
    for followed in [true, false] {
        // Turned about Y, the block's upright edge points along (sin, 0, cos).
        let mut s = turned_block(json!([0, 1, 0]));
        run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 20, "corner": [0, 50, 0], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Cut"}));
        run(&mut s, "sketch.line", json!({"points": [[90, 40], [90, 90]]}));
        run(&mut s, "sketch.finish", json!({}));
        let p = json!({"faces": [[50, 65, 20]], "body": "Plate", "sketch": "Cut", "direction": [-sin, 0, -cos], "name": "Split"});
        run(&mut s, "solid.split_face", with_line(p, "direction_ref", &json!({"edge": [10.0 * sin, 0, 10.0 * cos]}), followed));
        let got = smaller_top(&mut s);
        assert!(rel(got, split_piece(30.0)) < 1e-6, "{got} against {}", split_piece(30.0));
        turn_to_75(&mut s);
        let (got, want) = (smaller_top(&mut s), split_piece(if followed { 75.0 } else { 30.0 }));
        assert!(rel(got, want) < 1e-6, "followed {followed}: {got} against {want}");
    }
}

/// The area of the smaller piece of the split plate's top.
fn smaller_top(s: &mut Session) -> f64 {
    let faces = run(s, "model.faces", json!({"body": "Plate"}));
    let top = |f: &&Value| f["point"][2].as_f64().or_else(|| f["at"][2].as_f64()).is_some_and(|z| (z - 20.0).abs() < 1e-6);
    let areas = faces["faces"].as_array().unwrap().iter().filter(top).filter_map(|f| f["area"].as_f64());
    areas.fold(f64::INFINITY, f64::min)
}

/// What [`smaller_top`] is for a direction leaning `degrees` from Z: the line x = 90, 10 mm above the
/// 100 × 30 top, comes down on it at x = 90 − 10 tan, so the piece is 10 + 10 tan long.
fn split_piece(degrees: f64) -> f64 {
    30.0 * (10.0 + 10.0 * degrees.to_radians().det_tan())
}

/// The error feature `name` reports, empty for none.
fn error_of(s: &Session, name: &str) -> String {
    let id = s.doc.find_feature(name).unwrap().id;
    s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default()
}

/// When the block is gone, the feature that followed its edge or face says so, and builds nothing
/// at the old place.
#[test]
fn a_feature_whose_edge_or_face_is_gone_reports_it() {
    let mut s = growing_block();
    ring_profile(&mut s);
    run(&mut s, "solid.box", json!({"length": 110, "width": 20, "height": 20, "corner": [0, 50, 0], "body_name": "Bar"}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0], "body_name": "Cube"}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": end_edge(true), "operation": "new", "name": "Turn"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": end_edge(true), "count": 2, "name": "Round"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cube"], "dir1": [0, 0, 1], "dir1_ref": {"edge": [40, 0, 10]}, "count1": 2, "spacing1": 5, "name": "Row"}),
    );
    run(
        &mut s,
        "solid.parting_draft",
        json!({"plane": {"face": [40, 15, 10]}, "angle": "3 deg", "method": "shrink", "body": "Bar", "name": "Parting"}),
    );
    let bar = 110.0 * 400.0;
    assert!(body_volume(&s, "Bar") < bar);
    run(&mut s, "timeline.suppress", json!({"feature": "Base", "suppressed": true, "allow_errors": true}));
    for (feature, says) in [
        ("Turn", "no longer exists as it was picked"),
        ("Round", "no longer exists as it was picked"),
        ("Row", "no longer exists as it was picked"),
        ("Parting", "`Block`"),
    ] {
        let error = error_of(&s, feature);
        assert!(error.contains(says), "{feature}: `{error}`");
    }
    assert!(rel(body_volume(&s, "Bar"), bar) < 1e-9, "no draft at the old plane");
    run(&mut s, "timeline.suppress", json!({"feature": "Base", "suppressed": false}));
    for feature in ["Turn", "Round", "Row", "Parting"] {
        assert_eq!(error_of(&s, feature), "", "{feature} is back with the block");
    }
}

/// References a direction can't use are refused, and leave the design as it was.
#[test]
fn hostile_direction_references_are_refused_without_panicking() {
    let mut s = turned_block(json!([0, 0, 1]));
    let before = s.doc.to_json();
    for line in [
        json!("X"),
        json!({"type": "world", "axis": "X"}),
        json!({"edge": [1e308, 0, 0]}),
        json!({"edge": "a"}),
        json!({"sketch": 99, "curve": "l1"}),
        json!([1, 2]),
        json!(7),
    ] {
        let p = json!({"bodies": ["Block"], "dir1": [1, 0, 0], "dir1_ref": line, "count1": 2, "spacing1": 5});
        assert!(s.execute("solid.pattern.rectangular", &p).is_err(), "{line}");
        assert_eq!(s.doc.to_json(), before, "{line}");
    }
}

/// Build a part with `build` in a component of its own, then turn the component 90° about Z: a place
/// (x, y, z) in the part is shown at (−y, x, z), and commands take places as shown. The component
/// stays the active one.
fn in_a_turned_component(build: impl Fn(&mut Session)) -> Session {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    build(&mut s);
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}));
    assert_eq!(s.active_component, component);
    s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    s
}

/// The picks of a part in a turned component are followed there: the draft's face, and the
/// directions of a pattern and of a split.
#[test]
fn picks_in_a_turned_component_are_followed_where_the_part_is() {
    let mut s = in_a_turned_component(|s| {
        run(s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
        run(s, "solid.box", json!({"length": "len", "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    });
    run(&mut s, "solid.draft", json!({"faces": [[0, 20, 10]], "angle": "5 deg", "neutral": {"face": [-15, 40, 10]}, "name": "Lean"}));
    assert!(rel(body_volume(&s, "Block"), drafted_block(40.0, 40.0)) < 1e-6, "{}", body_volume(&s, "Block"));
    make_60_long(&mut s);
    assert!(rel(body_volume(&s, "Block"), drafted_block(60.0, 60.0)) < 1e-6, "{}", body_volume(&s, "Block"));

    let turned = |s: &mut Session, axis: Value| {
        run(s, "parameters.add", json!({"name": "turn", "expression": "30 deg"}));
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        run(s, "solid.move", json!({"bodies": ["Block"], "axis": axis, "angle": "turn"}));
    };
    let (cos, sin) = cos_sin(30.0);
    let mut s = in_a_turned_component(|s| {
        turned(s, json!([0, 0, 1]));
        run(s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0], "body_name": "Cube"}));
    });
    // The block's long edge at 30° in the part is shown at 120°.
    let p = json!({"bodies": ["Cube"], "dir1": [-sin, cos, 0], "dir1_ref": {"edge": [-20.0 * sin, 20.0 * cos, 0]}, "count1": 2, "spacing1": 20, "name": "Row"});
    run(&mut s, "solid.pattern.rectangular", p);
    let copies = |s: &Session, degrees: f64| {
        let (cos, sin) = cos_sin(degrees);
        cube_at(s, Vec3::new(-0.5, 100.5, 0.5)) + cube_at(s, Vec3::new(-0.5 + 20.0 * cos, 100.5 + 20.0 * sin, 0.5))
    };
    assert_eq!(copies(&s, 120.0), 2);
    turn_to_75(&mut s);
    assert_eq!(copies(&s, 165.0), 2);

    let mut s = in_a_turned_component(|s| {
        turned(s, json!([0, 1, 0]));
        run(s, "solid.box", json!({"length": 100, "width": 30, "height": 20, "corner": [0, 50, 0], "body_name": "Plate"}));
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Cut"}));
        run(s, "sketch.line", json!({"points": [[90, 40], [90, 90]]}));
        run(s, "sketch.finish", json!({}));
    });
    let edge = json!({"edge": [0, 10.0 * sin, 10.0 * cos]});
    let p = json!({"faces": [[-65, 50, 20]], "body": "Plate", "sketch": "Cut", "direction": [0, -sin, -cos], "direction_ref": edge, "name": "Split"});
    run(&mut s, "solid.split_face", p);
    for degrees in [30.0, 75.0] {
        run(&mut s, "parameters.change", json!({"name": "turn", "expression": format!("{degrees} deg")}));
        let (got, want) = (smaller_top(&mut s), split_piece(degrees));
        assert!(rel(got, want) < 1e-6, "{degrees}: {got} against {want}");
    }
}

/// A 20 × 20 bar from x = 0 to 110 drafted by `angles` (degrees) away from a plane at x = `at`: beyond
/// it, and before it. The integral of (20 − 2 d tan a)² over the distance d from the plane.
fn parted_bar(at: f64, angles: [f64; 2]) -> f64 {
    let half = |h: f64, degrees: f64| {
        let t = degrees.to_radians().det_tan();
        400.0 * h - 40.0 * t * h * h + 4.0 / 3.0 * t * t * h * h * h
    };
    half(110.0 - at, angles[0]) + half(at, angles[1])
}

/// The same bar with one side drafted 5° about a plane at x = `at`, as [`drafted_block`].
fn drafted_bar(at: f64) -> f64 {
    let wedge = |from: f64| from * from / 2.0 * 20.0 * 5f64.to_radians().det_tan();
    110.0 * 400.0 + wedge(at) - wedge(110.0 - at)
}

/// A draft and a parting draft of the bar from (0, 50, 0) to (110, 70, 20), about the end face of
/// [`growing_block`], with the volume each leaves for the block's length.
fn bar_drafts() -> [(&'static str, &'static str, Value, fn(f64) -> f64); 2] {
    [
        ("solid.draft", "neutral", json!({"faces": [[20, 50, 10]], "body": "Bar", "angle": "5 deg", "name": "Lean"}), drafted_bar),
        ("solid.parting_draft", "plane", json!({"angle": "3 deg", "angle2": "5 deg", "method": "shrink", "body": "Bar", "name": "Lean"}), |at| {
            parted_bar(at, [3.0, 5.0])
        }),
    ]
}

fn with(mut p: Value, key: &str, value: Value) -> Value {
    p[key] = value;
    p
}

/// A body an older design keeps moved in its component (`body_offsets`), here by a half turn: its
/// draft follows the face too, and a parting draft's two angles stay on their sides.
#[test]
fn a_draft_of_a_body_moved_in_its_component_follows_the_face() {
    for (command, key, params, want) in bar_drafts() {
        let mut s = growing_block();
        run(&mut s, "solid.box", json!({"length": 110, "width": 20, "height": 20, "corner": [0, -70, 0], "body_name": "Bar"}));
        let half_turn = solidcraft_doc::rigid(Vec3::new(110.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, PI);
        s.doc_mut().body_offsets.insert("Bar".into(), half_turn);
        s.refresh();
        let made = run(&mut s, command, with(params, key, json!({"face": [40, 15, 10]})));
        assert!(made["note"].is_null() && made["warning"].is_null(), "{command}: {made}");
        assert!(rel(body_volume(&s, "Bar"), want(40.0)) < 1e-6, "{command}: {} against {}", body_volume(&s, "Bar"), want(40.0));
        make_60_long(&mut s);
        assert!(rel(body_volume(&s, "Bar"), want(60.0)) < 1e-6, "{command}: {} against {}", body_volume(&s, "Bar"), want(60.0));
    }
}

/// The draft of a body in another component placed elsewhere keeps the plane the face has now, and
/// says so; one asked for a fixed plane, by the face or in numbers, has nothing to say.
#[test]
fn a_draft_that_cannot_follow_the_face_says_so() {
    let fixed = json!({"face": [40, 15, 10], "fixed": true});
    let numbers = json!({"origin": [40, 0, 0], "normal": [1, 0, 0]});
    for (command, key, params, want) in bar_drafts() {
        for (plane, says) in [(json!({"face": [40, 15, 10]}), true), (fixed.clone(), false), (numbers.clone(), false)] {
            let mut s = growing_block();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
            run(&mut s, "solid.box", json!({"length": 110, "width": 20, "height": 20, "corner": [0, 50, 0], "body_name": "Bar"}));
            // Placed 5 up: elsewhere, and still beside the block.
            let occurrence = s.doc.occurrence_of(part).unwrap().id;
            run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 5]}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
            let made = run(&mut s, command, with(params.clone(), key, plane.clone()));
            let told = [&made["warning"], &made["note"]].iter().any(|v| v.to_string().contains("in another component"));
            assert_eq!(told, says, "{command} {plane}: {made}");
            make_60_long(&mut s);
            assert!(rel(body_volume(&s, "Bar"), want(40.0)) < 1e-6, "{command} {plane}: {}", body_volume(&s, "Bar"));
        }
    }
}

/// Copied without the block into a part, or from a part into the root, a draft goes on following the
/// block's face from where the copy is.
#[test]
fn a_draft_pasted_into_another_component_follows_the_face_left_behind() {
    for (command, key, params, want) in bar_drafts() {
        for (from_part, turned) in [(false, false), (false, true), (true, false)] {
            let mut s = growing_block();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
            if turned {
                let occurrence = s.doc.occurrence_of(part).unwrap().id;
                run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}));
            }
            let place = |in_part: bool| if in_part { json!(part) } else { json!("root") };
            run(&mut s, "component.activate", json!({"component": place(from_part)}));
            run(&mut s, "solid.box", json!({"length": 110, "width": 20, "height": 20, "corner": [0, 50, 0], "body_name": "Bar", "name": "Rail"}));
            run(&mut s, command, with(params.clone(), key, json!({"face": [40, 15, 10]})));
            run(&mut s, "timeline.copy", json!({"features": ["Rail", "Lean"]}));
            run(&mut s, "component.activate", json!({"component": place(!from_part)}));
            run(&mut s, "timeline.paste", json!({}));
            for x in [40.0, 60.0] {
                run(&mut s, "parameters.change", json!({"name": "len", "expression": format!("{x} mm")}));
                assert!(
                    s.model.results.iter().all(|r| r.error.is_none()),
                    "{command}, from part {from_part}, turned {turned}: {:?}",
                    s.model.results
                );
                let st = s.world_state().unwrap();
                let bars: Vec<f64> =
                    st.bodies.iter().filter(|b| b.name.starts_with("Bar")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
                assert_eq!(bars.len(), 2, "{command}");
                assert!(
                    bars.iter().all(|v| rel(*v, want(x)) < 1e-6),
                    "{command}, from part {from_part}, turned {turned}: {bars:?} against {}",
                    want(x)
                );
            }
        }
    }
}

/// A pattern copied with the axis its direction follows runs along the copy of that axis: turning the
/// original changes the original alone.
#[test]
fn a_pattern_copied_with_its_axis_follows_the_copied_axis() {
    let mut s = Session::default();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [10, 0, 0]}, "name": "Way"}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 0, 0], "body_name": "Cube", "name": "Made"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "dir1_ref": {"axis": "Way"}, "count1": 2, "spacing1": 20, "name": "Row"}),
    );
    run(&mut s, "timeline.copy", json!({"features": ["Way", "Made", "Row"]}));
    run(&mut s, "timeline.paste", json!({"translate": [0, 0, 50]}));
    let copies = |s: &Session, z: f64| [Vec3::new(20.5, 0.5, z), Vec3::new(0.5, 20.5, z)].map(|at| cube_at(s, at));
    assert_eq!([copies(&s, 0.5), copies(&s, 50.5)], [[1, 0], [1, 0]]);
    let turned = json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 10, 0]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Way", "command": "construct.axis.two_points", "params": turned}));
    let [original, copy] = [copies(&s, 0.5), copies(&s, 50.5)];
    assert_eq!(copy, [1, 0], "the copy still runs along its own axis");
    assert_eq!(original, [0, 1], "the original turns with its axis");
}
