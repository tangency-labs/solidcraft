#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::Session;
use cad_geom::det::DetMath;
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
    let mut s = crate::session();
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
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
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
    let mut s = crate::session();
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
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plane(&reopened, "Above").origin.z - 35.0).abs() < 1e-9);
    assert!((plane(&reopened, "Side").origin.x - 53.0).abs() < 1e-9);
}

/// #18489: an offset plane on a planar face tilts about the face plane's own axes (the axes the
/// untilted offset plane has), through its origin, and follows the face when the box changes.
#[test]
fn offset_plane_from_a_planar_face_tilts_about_the_face_plane_axes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, 20]}, "offset": 5, "name": "Flat"}));
    run(
        &mut s,
        "construct.plane.offset",
        json!({"base": {"face": [5, 5, 20]}, "offset": 5, "tilt_x": "30 deg", "tilt_y": "-15 deg", "name": "Tilted"}),
    );
    let turn = |v: Vec3, d: Vec3, deg: f64| {
        let (c, s) = (deg.to_radians().det_cos(), deg.to_radians().det_sin());
        v * c + d.cross(v) * s + d * (d.dot(v) * (1.0 - c))
    };
    let check = |s: &Session, z: f64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let (flat, tilted) = (plane(s, "Flat"), plane(s, "Tilted"));
        assert!((flat.origin.z - z).abs() < 1e-9, "{flat:?}");
        // About the flat plane's x by 30, then about the turned y by -15, through its origin.
        let y = turn(flat.y, flat.x, 30.0);
        let n = turn(turn(flat.normal(), flat.x, 30.0), y, -15.0);
        assert!(tilted.normal().dist(n) < 1e-9 && tilted.origin.dist(flat.origin) < 1e-9, "{flat:?} {tilted:?}");
    };
    check(&s, 25.0);
    run(&mut s, "timeline.edit", json!({"feature": "Base", "set": {"height": "30"}}));
    check(&s, 35.0);
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 35.0);
}

#[test]
fn offset_plane_rejects_bad_face_picks_without_panicking() {
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((plane(&reopened, "Out").origin.x - x0 - 80.0).abs() < 1e-9);
}

/// A Tab on an edge flange's far edge splits the flange's far face into a piece each side of the
/// tab, and neither piece can keep an attachment. The refusal says where its remedy goes,
/// `"fixed": true` in the face pick (`base`, not the command), and that pick makes the plane, 5 mm
/// off the piece where it is now (#23114: `fixed: true` beside `base` was ignored, and the same
/// refusal came back).
#[test]
fn offset_plane_from_a_far_face_piece_beside_a_tab_takes_the_fixed_plane_the_refusal_offers() {
    let mut s = crate::session();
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
    let mut s = crate::session();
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
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_slanted = plane(&reopened, "Slanted");
    assert!((reopened_slanted.origin.y - -30.0 * half).abs() < 1e-9, "{reopened_slanted:?}");
    assert!((reopened_slanted.origin.z - 30.0 * half).abs() < 1e-9, "{reopened_slanted:?}");
    assert!((reopened_slanted.normal().y - (-half)).abs() < 1e-9, "{reopened_slanted:?}");
}

/// Plane at Angle about an edge off the base goes through that edge with `through_axis`, and
/// keeps doing so as the edge moves; without it the base turns about the edge where it is (#6180).
#[test]
fn plane_at_angle_through_an_edge_off_the_base_goes_through_the_edge() {
    let mut s = crate::session();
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
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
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
    let mut s = crate::session();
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
    let mut s = crate::session();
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

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-6
}

/// #18489: Offset Plane from a sketch tilts as from a plane: about its own x by Tilt X, then
/// about its own y as Tilt X left it, both through its origin, which is the middle of the sketch's
/// geometry (here (120, 110), well off the world origin). R_x(30) R_y(20) taken on Z and X gives
/// the closed form. The tilts follow the sketch: a wider sketch moves the origin, not the normal.
#[test]
fn offset_plane_from_a_sketch_tilts_about_its_own_axes_through_the_sketchs_middle() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": [140, 120]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"sketch": sketch}, "offset": 5, "tilt_x": "30 deg", "tilt_y": "20 deg", "name": "Tilted"}));
    let (c20, s20, c30, s30) =
        (20_f64.to_radians().det_cos(), 20_f64.to_radians().det_sin(), 30_f64.to_radians().det_cos(), 30_f64.to_radians().det_sin());
    let (normal, x) = (Vec3::new(s20, -c20 * s30, c20 * c30), Vec3::new(c20, s20 * s30, -s20 * c30));
    let tilted = plane(&s, "Tilted");
    assert!(near(tilted.normal(), normal) && near(tilted.x, x), "{tilted:?}");
    assert!(near(tilted.origin, Vec3::new(120.0, 110.0, 5.0)), "turns through the sketch's middle: {tilted:?}");
    // Two layers, about x then about y, on the offset of the sketch.
    let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { base, about: Some(solidcraft_doc::InPlaneAxis::Y), .. } } =
        &s.doc.find_feature("Tilted").unwrap().kind
    else {
        panic!("tilted offset plane")
    };
    let PlaneRef::AtAngle { base, about: Some(solidcraft_doc::InPlaneAxis::X), .. } = base.as_ref() else { panic!("{base:?}") };
    assert!(matches!(base.as_ref(), PlaneRef::Offset { base, .. } if matches!(base.as_ref(), PlaneRef::Sketch { .. })), "{base:?}");

    // A line out to x = 200 moves the sketch's middle to x = 150: the plane goes with it, tilted the same.
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.line", json!({"points": [[140, 110], [200, 110]]}));
    run(&mut s, "sketch.finish", json!({}));
    let moved = plane(&s, "Tilted");
    assert!(near(moved.origin, Vec3::new(150.0, 110.0, 5.0)) && near(moved.normal(), normal) && near(moved.x, x), "{moved:?}");
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    let again = plane(&reopened, "Tilted");
    assert!(near(again.origin, moved.origin) && near(again.normal(), normal), "{again:?}");
}

/// Offset Plane from a sketch: parallel to the sketch's plane, with the sketch's axes and its
/// origin at the middle of the sketch's geometry (the centre of the box round its curves), and it
/// follows the sketch as its curves change. A sketch on a face follows the face.
#[test]
fn offset_plane_from_a_sketch_sits_over_the_middle_of_the_sketch() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": [140, 120]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"sketch": sketch}, "offset": 5, "name": "OverSketch"}));
    let over = plane(&s, "OverSketch");
    assert!(near(over.origin, Vec3::new(120.0, 110.0, 5.0)), "{over:?}");
    assert!(near(over.x, Vec3::X) && near(over.y, Vec3::Y), "{over:?}");
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &s.doc.find_feature("OverSketch").unwrap().kind else {
        panic!("offset plane")
    };
    assert!(matches!(base.as_ref(), PlaneRef::Sketch { .. }), "{base:?}");

    // A line drawn out to x = 200 widens the sketch's box: the middle moves to x = 150.
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.line", json!({"points": [[140, 110], [200, 110]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(near(plane(&s, "OverSketch").origin, Vec3::new(150.0, 110.0, 5.0)), "{:?}", plane(&s, "OverSketch"));
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(near(plane(&reopened, "OverSketch").origin, Vec3::new(150.0, 110.0, 5.0)));

    // By name too; a sketch on the top of a 40 x 20 x 10 box moves up with it.
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [30, 15, 10]}, "project_edges": false, "name": "OnTop"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"sketch": "OnTop"}, "offset": 3, "name": "OverTop"}));
    let top = plane(&s, "OverTop");
    assert!((top.origin.z - 13.0).abs() < 1e-9 && (top.normal().z - 1.0).abs() < 1e-9, "{top:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": "25"}}));
    assert!((plane(&s, "OverTop").origin.z - 28.0).abs() < 1e-9, "{:?}", plane(&s, "OverTop"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    // Deleting the sketch takes the plane built on it along.
    run(&mut s, "timeline.delete", json!({"features": ["OnTop"]}));
    assert!(s.doc.find_feature("OverTop").is_none());
    assert!(s.doc.find_feature("OverSketch").is_some());

    // Not a sketch, or no such sketch: refused, nothing added.
    for base in [json!({"sketch": "Block"}), json!({"sketch": 9999}), json!({"sketch": true}), json!({"sketch": sketch, "offset": 1})] {
        let features = s.doc.features.len();
        assert!(s.execute("construct.plane.offset", &json!({"base": base, "offset": 5})).is_err(), "{base}");
        assert_eq!(s.doc.features.len(), features, "{base}");
    }
}

/// Offset Plane from a planar face: its origin is the middle of the face (its area centroid), not
/// where the world origin falls on the face, and it follows the middle when the face is resized.
#[test]
fn offset_plane_from_a_face_sits_over_the_middle_of_the_face_and_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 15, 10]}, "offset": 5, "name": "Above"}));
    // The top face runs over [0, 40] x [0, 20]: its middle is (20, 10).
    let above = plane(&s, "Above");
    assert!(near(above.origin, Vec3::new(20.0, 10.0, 15.0)), "{above:?}");
    assert!((above.normal().z - 1.0).abs() < 1e-9, "{above:?}");
    // The side face x = 40 runs over y in [0, 20] and z in [0, 10]: its middle is (40, 10, 5).
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [40, 2, 2]}, "offset": 3, "name": "Side"}));
    assert!(near(plane(&s, "Side").origin, Vec3::new(43.0, 10.0, 5.0)), "{:?}", plane(&s, "Side"));
    // A fixed pick keeps the middle the face has now.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [30, 15, 10], "fixed": true}, "offset": 1, "name": "Fixed"}));
    assert!(near(plane(&s, "Fixed").origin, Vec3::new(20.0, 10.0, 11.0)), "{:?}", plane(&s, "Fixed"));

    // Longer, wider and taller: the top's middle is now (30, 15) at z = 12.
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"length": "60", "width": "30", "height": "12"}}));
    assert!(near(plane(&s, "Above").origin, Vec3::new(30.0, 15.0, 17.0)), "{:?}", plane(&s, "Above"));
    assert!(near(plane(&s, "Side").origin, Vec3::new(63.0, 15.0, 6.0)), "{:?}", plane(&s, "Side"));
    assert!(near(plane(&s, "Fixed").origin, Vec3::new(20.0, 10.0, 11.0)), "{:?}", plane(&s, "Fixed"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(near(plane(&reopened, "Above").origin, Vec3::new(30.0, 15.0, 17.0)));
}

/// The middle of a face that is not a rectangle is its area centroid: a 20 x 20 square cut from
/// the corner of a 60 x 30 top leaves an L of 1400 mm², whose middle is
/// ((1800·30 - 400·10) / 1400, (1800·15 - 400·10) / 1400) = (35.714…, 16.428…).
#[test]
fn offset_plane_from_an_l_shaped_face_sits_over_its_area_centroid() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 12, "name": "Block", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 40, "corner": [0, 0, -1], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [50, 25, 12]}, "offset": 5, "name": "Above"}));
    let l = plane(&s, "Above");
    assert!(near(l.origin, Vec3::new(50_000.0 / 1400.0, 23_000.0 / 1400.0, 17.0)), "{l:?}");
}

/// A design saved before Offset Plane took the face's middle keeps its plane where it was saved,
/// where the world origin falls on the face, through a rebuild, a save and an edit of the plane
/// that keeps its face (`centred: false`, as the window sends it).
#[test]
fn an_older_offset_plane_from_a_face_keeps_its_origin() {
    // As 0.59 saved a 40 x 20 x 10 box with a plane 5 mm over its top.
    let saved = r#"{"features":[{"body_names":["Body1"],"corner":[0.0,0.0,0.0],"height":"10","id":1,"length":"40","name":"Block","operation":"new_body","param_names":["d1","d2","d3"],"suppressed":false,"type":"box","width":"20"},{"id":2,"name":"FromFace","param_names":["d4"],"plane":{"base":{"anchor":{"author_path":[],"component":0,"coordinates":[0.0,0.0],"path":[],"target":{"body":"Body1","certificate":{"axis":2,"high":true,"kind":"box"},"name":"F1:+z","origin_feature":1,"point":[0.0,0.0,10.0]},"x_axis":[1.0,0.0]},"at":[30.0,15.0,10.0],"name":"F1:+z","plane":{"origin":[0.0,0.0,10.0],"x_dir":[1.0,0.0,0.0],"y_dir":[0.0,1.0,0.0]},"type":"face"},"distance":"5","type":"offset"},"suppressed":false,"type":"construction_plane"}],"format":"solidcraft/84","name":"before","next_component_color_index":0,"next_id":3,"params":[],"reserved_body_names":["Body1"],"units":"mm"}"#;
    let mut s = Session::new(Document::from_json(saved).unwrap());
    assert!(near(plane(&s, "FromFace").origin, Vec3::new(0.0, 0.0, 15.0)), "{:?}", plane(&s, "FromFace"));
    let json = s.doc.to_json();
    assert!(!json.contains("centred"), "{json}");
    run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": "12"}}));
    assert!(near(plane(&s, "FromFace").origin, Vec3::new(0.0, 0.0, 17.0)), "{:?}", plane(&s, "FromFace"));
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(near(plane(&reopened, "FromFace").origin, Vec3::new(0.0, 0.0, 17.0)));
    let edit = |centred: Value| {
        json!({"feature": "FromFace", "command": "construct.plane.offset",
            "params": {"base": {"face": [30, 15, 12]}, "offset": "6", "centred": centred}})
    };
    run(&mut s, "timeline.redefine", edit(json!(false)));
    assert!(near(plane(&s, "FromFace").origin, Vec3::new(0.0, 0.0, 18.0)), "{:?}", plane(&s, "FromFace"));
    assert!(s.execute("timeline.redefine", &edit(json!("no"))).is_err());
    // Picked again without it: the plane takes the face's middle.
    run(&mut s, "timeline.redefine", edit(Value::Null));
    assert!(near(plane(&s, "FromFace").origin, Vec3::new(20.0, 10.0, 18.0)), "{:?}", plane(&s, "FromFace"));
}
