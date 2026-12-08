#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use solidcraft_math::det::DetMath;
use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::construct::ConstructGeom;
use solidcraft_doc::{Document, FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec3};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

fn plane(s: &Session, name: &str) -> Plane {
    let state = s.model.state();
    match state.construct.iter().find(|c| c.name == name).map(|c| &c.geom) {
        Some(ConstructGeom::Plane(p)) => *p,
        other => panic!("construction plane `{name}`: {other:?}"),
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
}

#[test]
fn offset_plane_follows_a_3d_spline_node_after_moving_and_reopening() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane":{"origin":[100,200,300],"x_dir":[0,1,0],"y_dir":[0,0,1]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire =
        run(&mut s, "sketch.spline3d", json!({"points":[[110,210,310],[120,230,330],[140,260,360]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    for (name, index, z) in [("Middle", 1, 330.0), ("Tip", 2, 360.0)] {
        run(&mut s, "construct.plane.offset", json!({"base":"XY","through":{"sketch":sketch,"point":format!("{wire}:{index}")},"name":name}));
        assert!((plane(&s, name).origin.z - z).abs() < 1e-9);
    }
    run(&mut s, "sketch.edit", json!({"sketch":sketch}));
    run(&mut s, "sketch.move3d", json!({"wire":wire,"index":2,"by":[0,0,7]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((plane(&s, "Tip").origin.z - 367.0).abs() < 1e-9);
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plane(&reopened, "Tip").origin.z - 367.0).abs() < 1e-9);
    assert!((plane(&reopened, "Middle").origin.z - 330.0).abs() < 1e-9);
    for index in ["9999", "-1", "not-an-index"] {
        let before = s.doc.to_json();
        assert!(
            s.execute(
                "construct.plane.offset",
                &json!({
                    "base":"XY", "through":{"sketch":sketch,"point":format!("{wire}:{index}")}
                })
            )
            .is_err()
        );
        assert_eq!(s.doc.to_json(), before, "an invalid node must not change the design");
    }
}

#[test]
fn offset_plane_from_a_planar_face_follows_the_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));

    // Top face (z = 20), 5 mm out along its normal.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, 20]}, "offset": 5, "name": "Above"}));
    let above = plane(&s, "Above");
    assert!((above.origin.z - 25.0).abs() < 1e-9, "{above:?}");
    assert!((above.normal().z.abs() - 1.0).abs() < 1e-9, "{above:?}");
    // Stored as an exact face attachment, not a frozen copy of the plane.
    let feature = s.doc.find_feature("Above").unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &feature.kind else { panic!("offset plane") };
    assert!(matches!(base.as_ref(), PlaneRef::Face { anchor: Some(_), .. }), "{base:?}");

    // Side face (x = 40), 3 mm out.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [40, 15, 10]}, "offset": 3, "name": "Side"}));
    let side = plane(&s, "Side");
    assert!((side.origin.x - 43.0).abs() < 1e-9, "{side:?}");
    assert!((side.normal().x.abs() - 1.0).abs() < 1e-9, "{side:?}");

    // A 10 × 10 × 10 pad sketched on the new plane sits 5 mm above the box.
    run(&mut s, "sketch.create", json!({"plane": "Above"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new"}));
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&s) - (40.0 * 30.0 * 20.0 + 1000.0)).abs() < 1e-6, "{}", volume(&s));

    // Taller and longer box: both planes move with their faces.
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "30", "length": "50"}}));
    assert!((plane(&s, "Above").origin.z - 35.0).abs() < 1e-9);
    assert!((plane(&s, "Side").origin.x - 53.0).abs() < 1e-9);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    // Saved and reopened, the attachment still resolves.
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plane(&reopened, "Above").origin.z - 35.0).abs() < 1e-9);
    assert!((plane(&reopened, "Side").origin.x - 53.0).abs() < 1e-9);
}

#[test]
fn offset_plane_rejects_bad_face_picks_without_panicking() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    for base in [
        json!({"face": [100, 100, 100]}),
        json!({"face": [1e300, 0, 0]}),
        json!({"face": "top"}),
        json!({"face": [5, 5]}),
        json!({"face": [5, 5, 20], "index": 0}),
        json!({"face": [5, 5, 20], "body": 7, "index": 0}),
    ] {
        let features = s.doc.features.len();
        assert!(s.execute("construct.plane.offset", &json!({"base": base, "offset": 5})).is_err(), "{base}");
        assert_eq!(s.doc.features.len(), features, "{base}");
    }
}

/// #3567: an Offset Plane redefined with itself as its base was accepted while the old plane
/// stood beside the new one, and then failed with "plane offsets nested too deeply". It is
/// refused with a plain message, and the plane is left as it was.
#[test]
fn offset_plane_redefined_on_itself_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [10, 0, 0]}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 0, 10]}, "offset": 10, "name": "Side"}));
    assert!((plane(&s, "Side").origin.y + 10.0).abs() < 1e-9, "{:?}", plane(&s, "Side"));
    let saved = s.doc.to_json();
    let redefine = |base: Value| json!({"feature": "Side", "command": "construct.plane.offset", "params": {"base": base, "offset": "7"}});
    let e = s.execute("timeline.redefine", &redefine(json!("Side"))).unwrap_err().to_string();
    assert!(e.contains("can't be built on itself"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
    // The same edit on the face it was built on works.
    run(&mut s, "timeline.redefine", redefine(json!({"face": [30, 0, 10]})));
    assert!((plane(&s, "Side").origin.y + 7.0).abs() < 1e-9, "{:?}", plane(&s, "Side"));
}

/// A flat face of a sheet is kept by its name, as a sketch on it is (the model's name, after what
/// made it, #7990): the plane follows the flange when the sheet changes (it stayed where the face
/// was picked).
#[test]
fn offset_plane_from_a_sheet_flange_face_follows_the_flange() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "R1", "thickness": "1 mm", "bend_radius": "1 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [320, 200]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 320}));
    let width = d["param"].as_str().or_else(|| d["name"].as_str()).unwrap_or("d1").to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let base = s.doc.features.last().map_or(0, |f| f.id);
    run(&mut s, "sheet.flange", json!({"edges": [[320, 100, 1]], "height": 30}));
    let flange = s.doc.features.last().map_or(0, |f| f.id);
    // The flange's inner face, picked as model.faces lists it (body and index), 5 mm out along its normal.
    let name = format!("F{flange}:top:F{base}:side:l2");
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    let face = faces["faces"].as_array().unwrap().iter().find(|f| f["name"].as_str() == Some(name.as_str())).unwrap().clone();
    run(
        &mut s,
        "construct.plane.offset",
        json!({"base": {"face": face["point"], "body": "Body1", "index": face["index"]}, "offset": 5, "name": "Out"}),
    );
    let out = plane(&s, "Out");
    assert!((out.normal().x.abs() - 1.0).abs() < 1e-9, "{out:?}");
    let x0 = out.origin.x;
    // 80 mm wider: the flange moves 80 mm along x, and the plane with it.
    run(&mut s, "parameters.change", json!({"name": width, "expression": "400"}));
    let moved = plane(&s, "Out");
    assert!((moved.origin.x - x0 - 80.0).abs() < 1e-9, "{x0} -> {moved:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // Reopened, the attachment still resolves where the face is.
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plane(&reopened, "Out").origin.x - x0 - 80.0).abs() < 1e-9);
}

/// A Tab on an edge flange's far edge splits the flange's far face into a piece each side of the
/// tab, and neither piece can keep an attachment. The refusal says where its remedy goes,
/// `"fixed": true` in the face pick (`base`, not the command), and that pick makes the plane, 5 mm
/// off the piece where it is now (#23114: `fixed: true` beside `base` was ignored, and the same
/// refusal came back).
#[test]
fn offset_plane_from_a_far_face_piece_beside_a_tab_takes_the_fixed_plane_the_refusal_offers() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [300, 300]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Sketch1"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[120, 300, 0]], "height": 90}));
    let flange = s.doc.features.last().map_or(0, |f| f.id);
    let far = |s: &mut Session| -> Vec<Value> {
        let faces = run(s, "model.faces", json!({"body": "Body1"}));
        let stem = format!("F{flange}:far:");
        faces["faces"].as_array().unwrap().iter().filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with(&stem))).cloned().collect()
    };
    let whole = far(&mut s);
    assert_eq!(whole.len(), 1, "one far face before the tab: {whole:?}");
    let z = whole[0]["point"][2].as_f64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 300, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, z], "p1": [200, z - 20.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.tab", json!({"sketch": "Sketch2"}));
    let pieces: Vec<Value> = far(&mut s).into_iter().filter(|f| (f["point"][2].as_f64().unwrap() - z).abs() < 1e-6).collect();
    assert_eq!(pieces.len(), 2, "the tab splits the far face in two: {pieces:?}");
    for (k, piece) in pieces.iter().enumerate() {
        let pick = json!({"face": piece["point"], "body": "Body1", "index": piece["index"]});
        let before = s.doc.to_json();
        let refused = s.execute("construct.plane.offset", &json!({"base": pick, "offset": "5 mm", "fixed": true})).unwrap_err().to_string();
        assert!(refused.contains("can't keep an attachment"), "{refused}");
        assert!(refused.contains("\"fixed\": true to the face pick"), "the refusal says where fixed goes: {refused}");
        assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
        let mut fixed = pick.clone();
        fixed["fixed"] = json!(true);
        let name = format!("Out{k}");
        run(&mut s, "construct.plane.offset", json!({"base": fixed, "offset": "5 mm", "name": name}));
        let feature = s.doc.find_feature(&name).unwrap();
        let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &feature.kind else { panic!("offset plane") };
        assert!(matches!(base.as_ref(), PlaneRef::Custom { .. }), "{name}: a fixed plane: {base:?}");
        let out = plane(&s, &name);
        assert!((out.normal().z.abs() - 1.0).abs() < 1e-9, "{out:?}");
        assert!(((out.origin.z - z).abs() - 5.0).abs() < 1e-9, "{name}: 5 mm off the piece at z = {z}: {out:?}");
    }
}

#[test]
fn plane_at_angle_from_a_planar_face_follows_the_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));

    // Top face (z = 20), 45 degrees about X axis.
    run(&mut s, "construct.plane.at_angle", json!({"base": {"face": [5, 5, 20]}, "axis": "X", "angle": "45 deg", "name": "Slanted"}));
    let slanted = plane(&s, "Slanted");
    // Base plane has normal Z and its origin on the top face, (0, 0, 20). Rotated 45 degrees
    // about X: the origin is (0, -20/sqrt(2), 20/sqrt(2)) and the normal [0, -sin(45), cos(45)].
    let half = 1.0_f64 / 2.0_f64.sqrt();
    assert!(slanted.origin.x.abs() < 1e-9, "{slanted:?}");
    assert!((slanted.origin.y - -20.0 * half).abs() < 1e-9, "{slanted:?}");
    assert!((slanted.origin.z - 20.0 * half).abs() < 1e-9, "{slanted:?}");
    assert!((slanted.normal().y - (-half)).abs() < 1e-9, "{slanted:?}");
    assert!((slanted.normal().z - half).abs() < 1e-9, "{slanted:?}");

    let feature = s.doc.find_feature("Slanted").unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { base, .. } } = &feature.kind else { panic!("at_angle plane") };
    assert!(matches!(base.as_ref(), PlaneRef::Face { anchor: Some(_), .. }), "{base:?}");

    // Height changes: the slanted plane moves with the top face (0, 0, 30).
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "30"}}));
    let slanted2 = plane(&s, "Slanted");
    assert!(slanted2.origin.x.abs() < 1e-9, "{slanted2:?}");
    assert!((slanted2.origin.y - -30.0 * half).abs() < 1e-9, "{slanted2:?}");
    assert!((slanted2.origin.z - 30.0 * half).abs() < 1e-9, "{slanted2:?}");
    assert!((slanted2.normal().y - (-half)).abs() < 1e-9, "{slanted2:?}");
    assert!((slanted2.normal().z - half).abs() < 1e-9, "{slanted2:?}");

    // Saved and reopened, the attachment still resolves.
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_slanted = plane(&reopened, "Slanted");
    assert!((reopened_slanted.origin.y - -30.0 * half).abs() < 1e-9, "{reopened_slanted:?}");
    assert!((reopened_slanted.origin.z - 30.0 * half).abs() < 1e-9, "{reopened_slanted:?}");
    assert!((reopened_slanted.normal().y - (-half)).abs() < 1e-9, "{reopened_slanted:?}");
}

/// Plane at Angle about an edge off the base goes through that edge with `through_axis`, and
/// keeps doing so as the edge moves; without it the base turns about the edge where it is (#6180).
#[test]
fn plane_at_angle_through_an_edge_off_the_base_goes_through_the_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    // The top front edge, along X at y = 0, z = 20; the base XY is 20 below it.
    let edge = json!({"edge": [20, 0, 20]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": edge, "angle": "45 deg", "through_axis": true, "name": "Through"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": edge, "angle": "45 deg", "name": "Turned"}));
    let half = 1.0_f64 / 2.0_f64.sqrt();
    let on_edge = |pl: &Plane, z: f64| [Vec3::new(0.0, 0.0, z), Vec3::new(40.0, 0.0, z)].map(|p| pl.height(p).abs());
    let through = plane(&s, "Through");
    assert!(on_edge(&through, 20.0).iter().all(|h| *h < 1e-9), "{through:?}");
    assert!((through.normal().y - (-half)).abs() < 1e-9 && (through.normal().z - half).abs() < 1e-9, "{through:?}");
    // Without the option: the same tilt, but still the box height off the edge, as before.
    let turned = plane(&s, "Turned");
    assert!(on_edge(&turned, 20.0).iter().all(|h| (h - 20.0).abs() < 1e-9), "{turned:?}");
    assert!((turned.normal().z - through.normal().z).abs() < 1e-9, "{turned:?}");

    // The edge rises with the box; the plane follows it, also saved and reopened.
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "30"}}));
    let moved = plane(&s, "Through");
    assert!(on_edge(&moved, 30.0).iter().all(|h| *h < 1e-9), "{moved:?}");
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(on_edge(&plane(&reopened, "Through"), 30.0).iter().all(|h| *h < 1e-9));
    let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { through_axis, .. } } = &reopened.doc.find_feature("Turned").unwrap().kind else {
        panic!("at_angle plane")
    };
    assert!(!through_axis, "a plane made without the option keeps turning about the axis where it is");
}

/// An axis not parallel to the base: the base is tilted onto it, so the plane holds the whole
/// axis at every angle. An axis square to the base has no such plane, and the option can't be
/// mixed with `direction_only` (#6180).
#[test]
fn plane_at_angle_through_a_slanted_axis_holds_it_and_refuses_a_square_one() {
    let mut s = Session::default();
    let axis = json!({"origin": [0, 0, 10], "dir": [1, 0, 1]});
    for (name, angle) in [("Flat", "0 deg"), ("Steep", "90 deg"), ("Odd", "33 deg")] {
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": angle, "through_axis": true, "name": name}));
        let pl = plane(&s, name);
        for p in [Vec3::new(0.0, 0.0, 10.0), Vec3::new(25.0, 0.0, 35.0), Vec3::new(-8.0, 0.0, 2.0)] {
            assert!(pl.height(p).abs() < 1e-9, "{name}: {p:?} off {pl:?}");
        }
    }
    // At 0° the least tilt: the normal stays square to Y, as close to Z as the axis allows.
    let flat = plane(&s, "Flat");
    let half = 1.0_f64 / 2.0_f64.sqrt();
    assert!(flat.normal().y.abs() < 1e-9 && (flat.normal().z - half).abs() < 1e-9, "{flat:?}");

    let features = s.doc.features.len();
    let square = s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Z", "angle": "30 deg", "through_axis": true}));
    assert!(square.is_err(), "{square:?}");
    let both =
        s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": axis, "angle": "30 deg", "through_axis": true, "direction_only": true}));
    assert!(both.is_err(), "{both:?}");
    // A string is not a yes, even with parameter checking off.
    let text = s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": axis, "angle": "30 deg", "through_axis": "true"}));
    assert!(text.is_err(), "{text:?}");
    // An axis a hair off the normal is square too: which way to tilt would be rounding noise.
    let hair = 1e-7_f64;
    let near = json!({"origin": [0, 0, 0], "dir": [hair.det_sin(), 0, hair.det_cos()]});
    let nearly = s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": near, "angle": "30 deg", "through_axis": true}));
    assert!(nearly.is_err(), "{nearly:?}");
    assert_eq!(s.doc.features.len(), features);
    // A little further off, the plane stands up and holds the axis.
    let tilt = 1e-5_f64;
    let steep = json!({"origin": [3, 0, 0], "dir": [tilt.det_sin(), 0, tilt.det_cos()]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": steep, "angle": "0 deg", "through_axis": true, "name": "Upright"}));
    let upright = plane(&s, "Upright");
    for t in [0.0, 50.0, -50.0] {
        let p = Vec3::new(3.0 + t * tilt.det_sin(), 0.0, t * tilt.det_cos());
        assert!(upright.height(p).abs() < 1e-9, "{p:?} off {upright:?}");
    }
    // Without the option, turning XY about Z stays a turn within the plane, as before.
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "Z", "angle": "30 deg", "name": "Spun"}));
    assert!((plane(&s, "Spun").normal().z - 1.0).abs() < 1e-9);
}

#[test]
fn plane_at_angle_rejects_bad_face_picks_without_panicking() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    for base in [
        json!({"face": [100, 100, 100]}),
        json!({"face": [1e300, 0, 0]}),
        json!({"face": "top"}),
        json!({"face": [5, 5]}),
        json!({"face": [5, 5, 20], "index": 0}),
        json!({"face": [5, 5, 20], "body": 7, "index": 0}),
    ] {
        let features = s.doc.features.len();
        assert!(s.execute("construct.plane.at_angle", &json!({"base": base, "axis": "X", "angle": "45 deg"})).is_err(), "{base}");
        assert_eq!(s.doc.features.len(), features, "{base}");
    }
}
