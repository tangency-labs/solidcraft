#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use solidcraft_math::det::DetMath;

// solidcore's own test support, read as it is: its expected volumes, not a design's geometry.
#[allow(clippy::disallowed_methods)]
#[path = "../../../../solidcore/crates/solidcore/tests/support/annular_samples.rs"]
mod annular_samples;

use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;
use std::f64::consts::PI;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}
fn check(s: &mut Session, want: f64, hole: bool, height: f64) {
    s.refresh();
    assert!(s.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let got: f64 = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    // Legacy linked outlines fit tessellated curves; enforce the existing 1e-4 material envelope.
    assert!((got - want).abs() < want * 1e-4, "{got} vs {want}");
    assert!(state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(5.0, 5.0, height - 1.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
    assert!(!state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(5.0, 5.0, height + 1.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
    if hole {
        assert!(
            !state
                .bodies
                .iter()
                .any(|b| b.body.classify_point(Vec3::new(20.0, 15.0, height - 1.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
        );
    }
}
#[test]
fn extrude_refuses_a_malformed_face_instead_of_using_the_last_sketch() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"name":"Base"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[50,0],"p1":[60,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();

    for mode in crate::schema::ParamCheck::ALL {
        s.param_check = mode;
        for face in [json!("F1:+z#[F1:+x]"), json!([5, 5]), json!([5, 5, "20"]), json!({"x": 5, "y": 5}), Value::Null] {
            let error = s.execute("solid.extrude", &json!({"face":face,"distance":5,"operation":"new"})).unwrap_err();
            assert!(matches!(&error, crate::EngineError::BadParams { cmd, msg } if cmd == "solid.extrude" && msg.contains("face")), "{error}");
            assert_eq!(s.doc.to_json(), before, "a refused face must leave the design unchanged");
        }
    }
    s.param_check = crate::schema::ParamCheck::Off;
    let features = s.doc.features.len();
    run(&mut s, "solid.extrude", json!({"distance":5,"operation":"new"}));
    assert_eq!(s.doc.features.len(), features + 1);
}

#[test]
fn generated_face_profiles_keep_exact_links_live_after_edit_and_reopen() {
    for hole in [false, true] {
        let mut s = Session::default();
        let base = run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"name":"Base"}))["feature"].as_u64().unwrap();
        if hole {
            run(&mut s, "sketch.create", json!({"plane":"XY"}));
            run(&mut s, "sketch.circle.center", json!({"center":[20,15],"radius":5}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"through_all":true,"operation":"cut"}));
        }
        let result = run(&mut s, "solid.extrude", json!({"face":[5,5,20],"distance":10,"operation":"new","name":"Pad"}));
        let pad = s.doc.feature(result["feature"].as_u64().unwrap()).unwrap();
        let FeatureKind::Extrude { sketch, .. } = pad.kind else { panic!("extrude") };
        let generated = s.doc.feature(sketch.0).unwrap();
        let FeatureKind::Sketch { plane, sketch: profile } = &generated.kind else { panic!("sketch") };
        let PlaneRef::Face { anchor: Some(anchor), .. } = plane else { panic!("the original Box cap remains exact after a hole cut") };
        assert_eq!(anchor.target.origin_feature, base);
        assert!(matches!(anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Box { axis: 2, high: true })));
        assert!(!profile.links.is_empty());
        assert!(profile.links.iter().all(|link| link.auto_face && !link.lost));
        let area = 1200.0 - if hole { 25.0 * PI } else { 0.0 };
        check(&mut s, area * 30.0, hole, 30.0);
        run(&mut s, "timeline.edit", json!({"feature":"Base","set":{"height":"25","length":"50"}}));
        let area = 1500.0 - if hole { 25.0 * PI } else { 0.0 };
        check(&mut s, area * 35.0, hole, 35.0);
        let edited = s.model.state();
        assert!(
            edited.bodies.iter().any(|body| body.body.classify_point(Vec3::new(49.0, 5.0, 34.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
        );
        assert!(
            !edited.bodies.iter().any(|body| body.body.classify_point(Vec3::new(51.0, 5.0, 34.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
        );
        assert!(edited.sketch(sketch.0).unwrap().sketch.links.iter().all(|link| link.auto_face && !link.lost));
        let solved = edited.sketch(sketch.0).unwrap().plane;
        assert!((solved.origin.z - 25.0).abs() < 1e-6);
        let before = s.model.state();
        let before_volume: f64 = before.bodies.iter().map(|body| solidcraft_kernel::measure(&body.body).unwrap().volume).sum();
        let before_bounds: Vec<_> = before.bodies.iter().map(|body| (body.name.clone(), body.mesh().bounds())).collect();
        let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        check(&mut reopened, area * 35.0, hole, 35.0);
        let after = reopened.model.state();
        let after_volume: f64 = after.bodies.iter().map(|body| solidcraft_kernel::measure(&body.body).unwrap().volume).sum();
        assert!((before_volume - after_volume).abs() < 1e-6);
        for (name, bounds) in before_bounds {
            let cold = after.body(&name).unwrap().mesh().bounds();
            assert!(bounds.min.dist(cold.min) < 1e-9 && bounds.max.dist(cold.max) < 1e-9);
        }
    }
}
#[test]
fn a_component_extruded_from_another_components_face_moves_independently() {
    let mut s = Session::default();
    let reference = run(&mut s, "component.create", json!({"name":"Reference","grounded":false}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20,"name":"Base","body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.extrude", json!({"face":[10,10,20],"distance":10,"operation":"new","body_name":"Pad"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let measure = |s: &mut Session, center: [f64; 3], volume: f64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let got = run(s, "inspect.center_of_mass", json!({"bodies":["Pad"]}));
        for (i, want) in center.iter().enumerate() {
            assert!((got["center"][i].as_f64().unwrap() - want).abs() < 1e-6, "{got}; expected {center:?}");
        }
        assert!((got["volume"].as_f64().unwrap() - volume).abs() < 1e-6, "{got}");
    };
    measure(&mut s, [10., 10., 25.], 4000.);
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[40,0,0],"capture":true}));
    measure(&mut s, [50., 10., 25.], 4000.);
    run(&mut s, "edit.undo", json!({}));
    measure(&mut s, [10., 10., 25.], 4000.);
    run(&mut s, "edit.redo", json!({}));
    measure(&mut s, [50., 10., 25.], 4000.);
    // Moving the reference is an assembly placement, not an edit to its shape.
    run(&mut s, "occurrence.move", json!({"occurrence":reference["occurrence"],"translate":[0,50,0],"capture":true}));
    measure(&mut s, [50., 10., 25.], 4000.);
    // Both the attached plane and its projected outline still follow source dimensions.
    run(&mut s, "timeline.edit", json!({"feature":"Base","set":{"length":"30","height":"25"}}));
    measure(&mut s, [55., 10., 30.], 6000.);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    measure(&mut reopened, [55., 10., 30.], 6000.);
    run(&mut reopened, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[0,0,10],"capture":true}));
    measure(&mut reopened, [55., 10., 40.], 6000.);
    run(&mut reopened, "timeline.copy", json!({"features":["Base","Sketch1","Extrude1"]}));
    run(&mut reopened, "timeline.paste", json!({"translate":[0,0,50]}));
    let copy = run(&mut reopened, "inspect.center_of_mass", json!({"bodies":["Pad (2)"]}));
    for (i, want) in [55., 10., 90.].iter().enumerate() {
        assert!((copy["center"][i].as_f64().unwrap() - want).abs() < 1e-6, "{copy}");
    }
    assert!((copy["volume"].as_f64().unwrap() - 6000.).abs() < 1e-6);
    // Reorganizing the feature definitions must preserve the captured context too.
    run(&mut reopened, "component.move_features", json!({"features":["Base","Sketch1","Extrude1"],"component":0}));
    measure(&mut reopened, [55., 10., 40.], 6000.);
}

#[test]
fn a_cross_component_face_profile_keeps_its_rotated_creation_context() {
    let mut s = Session::default();
    let source = run(&mut s, "component.create", json!({"name":"Reference","grounded":false}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Stock"}));
    run(&mut s, "occurrence.move", json!({"occurrence":source["occurrence"],"translate":[30,20,0],"angle":"90 deg"}));
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[-20,10,0],"angle":"-90 deg","capture":false}));
    run(&mut s, "solid.extrude", json!({"face":[20,30,20],"distance":10,"operation":"new","body_name":"Pad"}));
    assert!(s.pending_moves.is_empty(), "face capture records the author's pending placement");
    run(&mut s, "component.activate", json!({"component":0}));
    let center = |s: &mut Session, want: [f64; 3]| {
        let got = run(s, "inspect.center_of_mass", json!({"bodies":["Pad"]}));
        for (i, want) in want.iter().enumerate() {
            assert!((got["center"][i].as_f64().unwrap() - want).abs() < 1e-6, "{got}");
        }
        assert!((got["volume"].as_f64().unwrap() - 4000.).abs() < 1e-6);
    };
    center(&mut s, [20., 30., 25.]);
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[50,0,5],"angle":"90 deg","capture":false}));
    center(&mut s, [20., 20., 30.]);
    run(&mut s, "component.capture_position", json!({}));
    center(&mut s, [20., 20., 30.]);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    center(&mut reopened, [20., 20., 30.]);
}

#[test]
fn moving_the_original_face_derived_component_does_not_move_its_copies_backwards() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Reference"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20}));
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":0}));
    run(&mut s, "solid.extrude", json!({"face":[10,10,20],"distance":10,"operation":"new","body_name":"Pad"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[0,40,0]}));
    run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[0,80,0]}));
    run(&mut s, "occurrence.move", json!({"occurrence":copy["occurrence"],"translate":[10,0,0],"capture":true}));
    let centers = |s: &mut Session, original: [f64; 3]| {
        for (body, want) in [("Pad", original), ("Pad (Part:2)", [20., 50., 25.]), ("Pad (Part:3)", [10., 90., 25.])] {
            let got = run(s, "inspect.center_of_mass", json!({"bodies":[body]}));
            for (i, want) in want.iter().enumerate() {
                assert!((got["center"][i].as_f64().unwrap() - want).abs() < 1e-6, "{body}: {got}");
            }
            assert!((got["volume"].as_f64().unwrap() - 4000.).abs() < 1e-6, "{got}");
        }
    };
    centers(&mut s, [10., 10., 25.]);
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[40,0,0],"capture":true}));
    centers(&mut s, [50., 10., 25.]);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    centers(&mut reopened, [50., 10., 25.]);
    run(&mut reopened, "occurrence.move", json!({"occurrence":part["occurrence"],"angle":"90 deg","capture":true}));
    centers(&mut reopened, [-10., 50., 25.]);
}

#[test]
fn internal_capture_does_not_bypass_missing_ambiguous_or_invalid_path_picks() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"A"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"B"}));
    let before = s.doc.to_json();
    assert!(s.execute("solid.extrude", &json!({"face":[5,5,20],"distance":10,"operation":"new"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    for pick in [json!({"face":[5,5,20]}), json!({"face":[500,5,20]}), json!({"face":[5,5,20],"body":"A","index":0,"path":[999999]})] {
        assert!(super::super::sketch::face::capture_internal(&s, &pick, "internal", None).is_err(), "{pick}");
    }
}

#[test]
fn generated_profiles_and_press_pull_convert_rotated_occurrence_picks_once() {
    for hole in [false, true] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name":"Arm","grounded":false}));
        let cid = component["component"].as_u64().unwrap();
        let occ = component["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"name":"Base","body_name":"Stock"}));
        if hole {
            run(&mut s, "sketch.create", json!({"plane":"XY"}));
            run(&mut s, "sketch.circle.center", json!({"center":[20,15],"radius":5}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"through_all":true,"operation":"cut"}));
        }
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "occurrence.move", json!({"occurrence":occ,"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true}));
        run(&mut s, "component.activate", json!({"component":cid,"occurrence":occ}));
        run(&mut s, "solid.extrude", json!({"face":[35,0,15],"distance":10,"operation":"join"}));
        let area = 1200.0 - if hole { 25.0 * PI } else { 0.0 };
        check(&mut s, area * 30.0, hole, 30.0);
        run(&mut s, "solid.press_pull", json!({"face":[35,-10,15],"distance":5}));
        check(&mut s, area * 35.0, hole, 35.0);
        let before_cut = s.doc.to_json();
        run(&mut s, "solid.press_pull", json!({"face":[35,-15,15],"distance":-5}));
        let height = 30.0;
        check(&mut s, area * height, hole, height);
        let after_cut = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before_cut);
        check(&mut s, area * 35.0, hole, 35.0);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), after_cut);
        check(&mut s, area * height, hole, height);
        let world = s.world_state().unwrap();
        let occupied = Vec3::new(35.0, 21.0 - height, 15.0);
        let absent = Vec3::new(35.0, 19.0 - height, 15.0);
        assert!(world.bodies.iter().any(|body| body.body.classify_point(occupied).unwrap() == solidcraft_kernel::PointClass::Inside));
        assert!(!world.bodies.iter().any(|body| body.body.classify_point(absent).unwrap() == solidcraft_kernel::PointClass::Inside));
        if hole {
            assert!(
                !world
                    .bodies
                    .iter()
                    .any(|body| body.body.classify_point(Vec3::new(50.0, 21.0 - height, 25.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
            );
        }
        let before_volume: f64 = world.bodies.iter().map(|body| solidcraft_kernel::measure(&body.body).unwrap().volume).sum();
        let before_bounds: Vec<_> = world.bodies.iter().map(|body| (body.name.clone(), body.mesh().bounds())).collect();
        let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        let after = reopened.world_state().unwrap();
        assert!(after.bodies.iter().any(|body| body.body.classify_point(occupied).unwrap() == solidcraft_kernel::PointClass::Inside));
        let v: f64 = after.bodies.iter().map(|body| solidcraft_kernel::measure(&body.body).unwrap().volume).sum();
        assert!((v - area * height).abs() < area * height * 1e-4);
        assert!((v - before_volume).abs() < 1e-6);
        for (name, bounds) in before_bounds {
            let cold = after.body(&name).unwrap().mesh().bounds();
            assert!(bounds.min.dist(cold.min) < 1e-9 && bounds.max.dist(cold.max) < 1e-9);
        }
    }
}

/// A 40 x 30 x 20 box whose top is split at x = 20 and its left half raised 5 by Offset Face:
/// the raised top has no construction certificate, and an exact history name from the kernel's
/// offset history.
fn raised_half(s: &mut Session, body: &str) {
    run(s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":body}));
    run(s, "solid.split_face", json!({"faces":[[10,15,20]],"plane":{"origin":[20,0,0],"normal":[1,0,0]}}));
    run(s, "solid.offset_face", json!({"faces":[[10,15,20]],"distance":5}));
}

/// Internal capture of a face in another component whose occurrence has an uncaptured move:
/// the raised top has no construction certificate, but its exact history name keeps it, so the
/// capture is an exact (lineage) anchor on that occurrence's path, whose pending position is
/// captured when the attachment is made (`capture_positions`). Capturing changes nothing.
#[test]
fn internal_capture_in_another_component_anchors_an_offset_face_by_its_history_name() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = component["occurrence"].as_u64().unwrap();
    raised_half(&mut s, "Stock");
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,0,0],"capture":false}));
    let state = s.model.state();
    // The raised half's top.
    let end = state
        .body("Stock")
        .unwrap()
        .body
        .faces(1e-4)
        .unwrap()
        .into_iter()
        .find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.999) && (face.centroid.z - 25.0).abs() < 1e-6)
        .unwrap();
    assert!(state.body("Stock").unwrap().body.face_plane(end.index).is_none(), "the raised top has no construction certificate");
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let plane = super::super::sketch::face::capture_internal(
        &s,
        &json!({"face":[40,15,25],"body":"Stock","index":end.index,"path":[occurrence]}),
        "internal",
        None,
    )
    .unwrap();
    let anchor = super::super::sketch::face::anchor(&plane).expect("an exact attachment");
    assert_eq!(anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Lineage));
    assert_eq!(anchor.path, vec![occurrence]);
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
}

/// Extrude from a face in another component whose occurrence has an uncaptured move, where the
/// face has neither a construction certificate nor an exact history name: one of two arms of a
/// notched box's top that Split Face cut off on the same side of its plane, told apart only by
/// place. The face profile would take the legacy path, which can't capture the source's pending
/// position, so the extrude is refused and changes nothing.
#[test]
fn face_extrude_of_a_split_face_in_another_component_refuses_an_uncaptured_source() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = component["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Stock"}));
    run(&mut s, "solid.box", json!({"length":24,"width":10,"height":5,"corner":[16,10,15],"operation":"cut","targets":["Stock"]}));
    run(&mut s, "solid.split_face", json!({"faces":[[5,15,20]],"plane":{"origin":[28,0,0],"normal":[1,0,0]}}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,0,0],"capture":false}));
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let error = s.execute("solid.extrude", &json!({"face":[64,5,20],"distance":5,"operation":"new"})).unwrap_err();
    assert!(error.to_string().contains("capture the source occurrence position"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
}

/// The same split face, its component placed 30 mm out by an exploded view alone: the extrude
/// is refused because the view shows the face elsewhere than the design has it, which hiding the
/// view clears, not because of a position to capture, which Capture Position cannot (#31065).
#[test]
fn a_face_extrude_on_an_exploded_part_is_refused() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = component["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Stock"}));
    run(&mut s, "solid.box", json!({"length":24,"width":10,"height":5,"corner":[16,10,15],"operation":"cut","targets":["Stock"]}));
    run(&mut s, "solid.split_face", json!({"faces":[[5,15,20]],"plane":{"origin":[28,0,0],"normal":[1,0,0]}}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.create", json!({"name":"Other"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[-30,0,0],"body_name":"Other1"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "explode.create", json!({"name":"Out","moves":[{"occurrence":occurrence,"translate":[30,0,0]}]}));
    run(&mut s, "explode.show", json!({"view":"Out"}));
    let name = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.name.clone()).unwrap_or_default();
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let error = s.execute("solid.extrude", &json!({"face":[64,5,20],"distance":5,"operation":"new"})).unwrap_err().to_string();
    assert!(error.contains(&format!("`{name}` is shown in the exploded view `Out`: show it assembled (explode.show with no view) first")), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
    run(&mut s, "explode.show", json!({"view":null}));
    let r = run(&mut s, "solid.extrude", json!({"face":[34,5,20],"distance":5,"operation":"new"}));
    assert!(r["created_bodies"].as_array().is_some_and(|made| made.len() == 1), "assembled, the face extrudes: {r}");
}

/// A view that lists the split face's component with no move leaves it where the design has it:
/// the extrude is made, and the view's entry is not taken for a position to capture (#31065).
#[test]
fn a_face_extrude_on_a_part_an_exploded_view_leaves_in_place_is_made() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Source","grounded":false}));
    let occurrence = component["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Stock"}));
    run(&mut s, "solid.box", json!({"length":24,"width":10,"height":5,"corner":[16,10,15],"operation":"cut","targets":["Stock"]}));
    run(&mut s, "solid.split_face", json!({"faces":[[5,15,20]],"plane":{"origin":[28,0,0],"normal":[1,0,0]}}));
    run(&mut s, "component.activate", json!({"component":0}));
    let other = run(&mut s, "component.create", json!({"name":"Other"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[-30,0,0],"body_name":"Other1"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let moves = json!([{"occurrence":occurrence,"translate":[0,0,0]},{"occurrence":other,"translate":[-20,0,0]}]);
    run(&mut s, "explode.create", json!({"name":"Out","moves":moves}));
    run(&mut s, "explode.show", json!({"view":"Out"}));
    let placed = s.doc.occurrences.clone();
    let r = run(&mut s, "solid.extrude", json!({"face":[34,5,20],"distance":5,"operation":"new"}));
    assert!(r["created_bodies"].as_array().is_some_and(|made| made.len() == 1), "{r}");
    assert_eq!(s.doc.occurrences, placed);
}

#[test]
fn repeated_source_face_profile_requires_and_uses_the_exact_active_occurrence() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Repeated"}));
    let cid = component["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let copied = run(&mut s, "occurrence.copy", json!({"component":cid,"translate":[50,0,0]}));
    let occurrence = copied["occurrence"].as_u64().unwrap();
    let before = s.doc.to_json();
    let error = s.execute("solid.extrude", &json!({"face":[55,5,10],"distance":5,"operation":"new"})).unwrap_err();
    assert!(error.to_string().contains("activate the picked occurrence"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "component.activate", json!({"component":cid,"occurrence":occurrence}));
    run(&mut s, "solid.extrude", json!({"face":[55,5,10],"distance":5,"operation":"new"}));
    let state = s.world_state().unwrap();
    for x in [5.0, 55.0] {
        assert!(state.bodies.iter().any(|body| body.body.classify_point(Vec3::new(x, 5.0, 14.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
        assert!(!state.bodies.iter().any(|body| body.body.classify_point(Vec3::new(x, 5.0, 16.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
    }
}

/// #307: four pairs of holes touching at one line each (a ring pattern against a grid). Every
/// contact is the same up to rounding, so every hole is one face: 33 holes and 6 planes.
#[test]
fn tangent_hole_contacts_split_no_faces() {
    let recipe: Value = serde_json::from_str(RECIPE_307).unwrap();
    let mut s = Session::default();
    for c in recipe["commands"].as_array().unwrap() {
        s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let body = &m["bodies"][0];
    assert_eq!(body["face_types"], json!({"cylinder": 33, "plane": 6}), "{m}");
    assert_eq!(body["faces"], 39, "{m}");
}

const RECIPE_307: &str = r#"{"commands": [{"command": "sketch.create", "params": {"name": "Plate_sketch", "plane": "XY"}}, {"command": "sketch.line", "params": {"construction": false, "ids": ["l1"], "points": [[-50, -50], [50, -50]]}}, {"command": "sketch.line", "params": {"construction": false, "ids": ["l2"], "points": ["l1.end", [50, 50]]}}, {"command": "sketch.line", "params": {"construction": false, "ids": ["l3"], "points": ["l2.end", [-50, 50]]}}, {"command": "sketch.line", "params": {"construction": false, "ids": ["l4"], "points": ["l3.end", "l1.start"]}}, {"command": "sketch.finish", "params": {}}, {"command": "solid.extrude", "params": {"body_names": ["Plate"], "direction": "positive", "distance": 5, "name": "Plate", "operation": "new", "profiles": [{"loops": [{"curves": ["l1", "l2", "l3", "l4"], "outer": true}], "sketch": "Plate_sketch"}], "sketch": "Plate_sketch"}}, {"command": "sketch.create", "params": {"name": "HoleA", "plane": "XY"}}, {"command": "sketch.circle.center", "params": {"center": [-30, -30], "construction": false, "id": "c1", "radius": 5}}, {"command": "sketch.finish", "params": {}}, {"command": "solid.extrude", "params": {"body_names": ["Plate"], "direction": "positive", "name": "HoleA", "operation": "cut", "profiles": [{"loops": [{"curves": ["c1"], "outer": true}], "sketch": "HoleA"}], "sketch": "HoleA", "through_all": true}}, {"command": "solid.pattern.rectangular", "params": {"count1": 5, "count2": 5, "dir1": [1, 0, 0], "dir2": [0, 1, 0], "features": ["HoleA"], "name": "GridPattern", "spacing1": 15, "spacing2": 15}}, {"command": "sketch.create", "params": {"name": "HoleB", "plane": "XY"}}, {"command": "sketch.circle.center", "params": {"center": [25, 0], "construction": false, "id": "c1", "radius": 5}}, {"command": "sketch.finish", "params": {}}, {"command": "solid.extrude", "params": {"body_names": ["Plate"], "direction": "positive", "name": "HoleB", "operation": "cut", "profiles": [{"loops": [{"curves": ["c1"], "outer": true}], "sketch": "HoleB"}], "sketch": "HoleB", "through_all": true}}, {"command": "solid.pattern.circular", "params": {"angle": 360, "axis": {"dir": [0, 0, 1], "origin": [0, 0, 0]}, "count": 8, "features": ["HoleB"], "name": "RingPattern"}}]}"#;

/// #308: a blind cut ending inside a cylinder leaves thin strips of the cylinder wall beside
/// the cut; they must count as cylinder, not as a sphere or a freeform face.
#[test]
fn blind_cut_inside_a_cylinder_keeps_only_planes_and_cylinders() {
    let mut s = Session::default();
    let side = json!({"origin":[0,0,0],"x_dir":[0,0,-1],"y_dir":[0,1,0]});
    s.execute("solid.box", &json!({"length":40,"width":30,"height":3,"body_name":"Hinge"})).unwrap();
    for (name, radius, operation, extent) in
        [("Knuckle", 4, "join", json!({"distance":40})), ("Pin", 2, "cut", json!({"distance":100,"direction":"symmetric"}))]
    {
        s.execute("sketch.create", &json!({"name":name,"plane":side})).unwrap();
        s.execute("sketch.circle.center", &json!({"center":[-4,33],"radius":radius})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let mut p = json!({"sketch":name,"operation":operation,"body_names":["Hinge"]});
        p.as_object_mut().unwrap().extend(extent.as_object().unwrap().clone());
        s.execute("solid.extrude", &p).unwrap();
    }
    s.execute("sketch.create", &json!({"name":"Gap","plane":"XY"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0":[12,29],"p1":[28,40]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch":"Gap","operation":"cut","distance":3.3,"body_names":["Hinge"]})).unwrap();
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let body = &m["bodies"][0];
    assert_eq!(body["face_types"], json!({"cylinder": 2, "plane": 12}), "{m}");
    assert_eq!(body["faces"], 14, "{m}");
}

fn face_anchor(s: &Session, sketch: u64) -> solidcraft_doc::FaceAnchor {
    let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &s.doc.feature(sketch).unwrap().kind else {
        panic!("sketch {sketch} has no face anchor")
    };
    (**anchor).clone()
}

#[test]
fn join_keeps_exact_face_attachments_from_both_operands() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-10,-10],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let base = run(&mut s, "solid.extrude", json!({"distance":40,"name":"Base"}))["feature"].as_u64().unwrap();
    // A cross bar joined through the base (the shape of #420) and a boss joined on its top.
    run(&mut s, "sketch.create", json!({"plane":"YZ"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,20],"radius":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":20,"operation":"join"}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[0,0,40]}}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":4}));
    run(&mut s, "sketch.finish", json!({}));
    let boss = run(&mut s, "solid.extrude", json!({"distance":10,"operation":"join","name":"Boss"}))["feature"].as_u64().unwrap();
    assert_eq!(s.model.state().bodies.len(), 1);

    // The base's top around the boss, and the boss's own top (the Union's second operand).
    let on_base = run(&mut s, "sketch.create", json!({"plane":{"face":[8,8,40]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let on_boss = run(&mut s, "sketch.create", json!({"plane":{"face":[0,0,50]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(face_anchor(&s, on_base).target.origin_feature, base);
    assert_eq!(face_anchor(&s, on_boss).target.origin_feature, boss);

    // The attachments follow their faces through an upstream edit and a reopen.
    run(&mut s, "timeline.edit", json!({"feature":"Base","set":{"extent":{"distance":"50"}}}));
    s.refresh();
    assert!(s.model.results.iter().all(|result| result.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert!((state.sketch(on_base).unwrap().plane.origin.z - 50.0).abs() < 1e-6);
    assert!((state.sketch(on_boss).unwrap().plane.origin.z - 60.0).abs() < 1e-6);
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|result| result.error.is_none()), "{:?}", reopened.model.results);
    assert!((reopened.model.state().sketch(on_boss).unwrap().plane.origin.z - 60.0).abs() < 1e-6);
}

#[test]
fn join_gives_a_face_merged_from_both_operands_its_history_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[20,0,0],"operation":"join"}));
    // Both boxes' tops share one support: no single construction certificate owns it, but its
    // exact history names it (#491).
    let top = run(&mut s, "sketch.create", json!({"plane":{"face":[10,10,10]}}))["sketch"].as_u64().unwrap();
    assert_eq!(face_anchor(&s, top).target.certificate, Some(solidcraft_doc::config::FaceCertificate::Lineage));
    // An unshared support keeps its box role.
    run(&mut s, "sketch.finish", json!({}));
    let side = run(&mut s, "sketch.create", json!({"plane":{"face":[0,10,5]}}))["sketch"].as_u64().unwrap();
    assert!(matches!(face_anchor(&s, side).target.certificate, Some(solidcraft_doc::config::FaceCertificate::Box { axis: 0, high: false })));
}

#[test]
fn join_covering_a_whole_attached_face_loses_the_attachment_without_moving_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10,"name":"Block"}));
    let top = run(&mut s, "sketch.create", json!({"plane":{"face":[30,15,10]},"name":"Top"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[30,15],"radius":3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Top","distance":5,"operation":"join","name":"Peg"}));
    // An earlier join whose roof replaces Block's whole top.
    run(&mut s, "timeline.roll_to", json!({"feature":"Block"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"B"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[45,35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"B","distance":20,"operation":"join","name":"Boss"}));
    run(&mut s, "timeline.roll_to", json!({}));
    let failed = |s: &Session, id: u64| s.model.results.iter().find(|r| r.id == id).unwrap().error.is_some();
    assert!(failed(&s, top), "the attachment never follows the substitute roof");
    assert!(s.model.state().sketch(top).is_none());
    run(&mut s, "timeline.suppress", json!({"feature":"Boss","suppressed":true}));
    assert!(!failed(&s, top));
    assert!((s.model.state().sketch(top).unwrap().plane.origin.z - 10.).abs() < 1e-9);
}

fn certificate_of(s: &Session, sketch: u64) -> Option<solidcraft_doc::config::FaceCertificate> {
    let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &s.doc.feature(sketch).unwrap().kind else {
        return None;
    };
    anchor.target.certificate.clone()
}

#[test]
fn cylinder_primitive_caps_take_attachments_that_follow_edits_and_reopen() {
    use solidcraft_doc::config::FaceCertificate;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":40,"name":"Post"}));
    let top = run(&mut s, "sketch.create", json!({"plane":{"face":[2,1,40]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let bottom = run(&mut s, "sketch.create", json!({"plane":{"face":[2,1,0]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(certificate_of(&s, top), Some(FaceCertificate::CylinderCap { high: true }));
    assert_eq!(certificate_of(&s, bottom), Some(FaceCertificate::CylinderCap { high: false }));
    let heights = |s: &Session| {
        let state = s.model.state();
        (state.sketch(top).unwrap().plane.origin.z, state.sketch(bottom).unwrap().plane.origin.z)
    };
    run(&mut s, "timeline.edit", json!({"feature":"Post","set":{"height":"55","base":[0,0,5]}}));
    s.refresh();
    assert!(s.model.results.iter().all(|result| result.error.is_none()), "{:?}", s.model.results);
    let (high, low) = heights(&s);
    assert!((high - 60.).abs() < 1e-9 && (low - 5.).abs() < 1e-9, "{high} {low}");
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|result| result.error.is_none()), "{:?}", reopened.model.results);
    assert_eq!(heights(&reopened), (high, low));
}

#[test]
fn emboss_on_a_cylinder_wall_keeps_the_cap_attachable() {
    use solidcraft_doc::config::FaceCertificate;

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"name":"Post","body_name":"Post"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,-10,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Mark","depth":1,"face":[0,-10,6.5],"targets":["Post"]}));

    let cap = run(&mut s, "sketch.create", json!({"plane":{"face":[0,0,20]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    assert!(matches!(certificate_of(&s, cap), Some(FaceCertificate::CylinderCap { high: true } | FaceCertificate::Lineage)));

    run(&mut s, "timeline.edit", json!({"feature":"Post","set":{"height":"24"}}));
    let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|result| result.error.is_none()), "{:?}", reopened.model.results);
    assert!((reopened.model.state().sketch(cap).unwrap().plane.origin.z - 24.).abs() < 1e-9);
}

#[test]
fn crossed_cylinder_primitives_keep_their_caps_attachable() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":40}));
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":40,"base":[-20,0,20],"axis":"X","operation":"join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    for face in [[0., 0., 40.], [20., 0., 20.]] {
        let sketch = run(&mut s, "sketch.create", json!({"plane":{"face":face}}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        assert!(certificate_of(&s, sketch).is_some(), "{face:?}");
    }
}

#[test]
fn shelled_cylinder_floor_keeps_its_cap_identity() {
    use solidcraft_doc::config::FaceCertificate;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":40}));
    run(&mut s, "solid.shell", json!({"faces":[[2,1,40]],"thickness":2}));
    let floor = run(&mut s, "sketch.create", json!({"plane":{"face":[2,1,2]}}))["sketch"].as_u64().unwrap();
    assert!(
        matches!(
            certificate_of(&s, floor),
            Some(FaceCertificate::ShellPlanar { source, inner: true, .. }) if *source == FaceCertificate::CylinderCap { high: false }
        ),
        "{:?}",
        certificate_of(&s, floor)
    );
}

/// `shelled-cylinder-inner-steps-0.69.0.sc`, saved by SolidCraft 0.69.0: a cylinder r 10, 40 high,
/// shelled 2 with its top open, a boss r 3, 5 high on the inner floor, and the inner wall offset 1
/// into the cavity (#33075, which names a shell's moved faces anew on open). Both later steps pick
/// a face by the name the shell gave it. It opens and rebuilds as saved, and still finds both
/// faces when the cylinder grows.
///
/// By hand: the cylinder less a cavity of radius r = 10 - 2 - 1 = 7 over the h - 2 above the floor,
/// plus the boss: `pi (100 h - 49 (h - 2) + 9 5)`. That is `2183 pi` at h = 40 and `2438 pi` at 45.
#[test]
fn steps_on_a_shelled_cylinders_inner_faces_saved_by_0_69_0_still_find_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-cylinder-inner-steps-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |s: &mut Session, when: &str, want: f64| {
        let got = run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-9 * want, "{when}: {got} against {want}");
    };
    let clean = |s: &Session| {
        assert!(s.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()), "{:?}", s.model.results);
    };
    near(&mut s, "shown as saved", 2183.0 * PI);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same shape: {said:?}");
    clean(&s);
    near(&mut s, "rebuilt on open", 2183.0 * PI);
    run(&mut s, "timeline.edit", json!({"feature":"Post","set":{"height":"45"}}));
    s.refresh();
    clean(&s);
    near(&mut s, "taller", 2438.0 * PI);
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn failures(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect()
}

/// The slotted ring as `saved_by` saved it, computed again by this build: its volume and faces.
fn rebuilt_ring(saved_by: &str) -> (f64, u64) {
    let file = format!("src/tests/fixtures/slotted-ring-slab-fillet-{saved_by}.sc");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(failures(&s), Vec::<String>::new(), "saved by {saved_by}");
    let faces = run(&mut s, "inspect.measure", json!({}))["total"]["faces"].as_u64().unwrap();
    (total_volume(&mut s), faces)
}

/// #37119: a ring (radii 40 and 35) of two joined extrudes, slotted through one side, with a slab
/// joined on top, and a round of 1 on the slot's four upright edges, each picked below and above
/// the slab's joint. 0.18.2 named the outer wall after the second extrude or the slab
/// (`F4:side:a1`, `F8:side:a5`); it is named after the first now, and the round failed on open
/// with "no longer exists as it was picked".
///
/// 0.70.0 saved the same ring with today's names. Both build the same part: the ring's 8 faces and
/// 4 rounds.
#[test]
fn a_round_beside_a_wall_that_took_an_earlier_name_is_found_in_a_0_18_2_design() {
    let (new, new_faces) = rebuilt_ring("0.70.0");
    let (old, old_faces) = rebuilt_ring("0.18.2");
    assert_eq!((new_faces, old_faces), (12, 12));
    assert!((old - new).abs() < 1e-6 * new, "{old} against {new}");
}

/// A disc of radius 40, 25 high, of two joined extrudes (its wall is `F2:side:c1`, once
/// `F4:side:c1` too), cut off at x = 10 from y = `from` up, then `steps`, and a round on the edge at
/// (`x`, sqrt(40^2 - 10^2)). It returns the volume with the round on that edge as picked, and the
/// design with the edge stored as `old`, the name an old build gave it, and no body.
fn cut_disc_rounded_by_an_old_name(from: f64, steps: &[(&str, Value)], x: f64, old: &str) -> (Session, f64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": 1, "distance": 5, "operation": "new"}));
    run(&mut s, "solid.extrude", json!({"face": [0, 0, 5], "distance": 20, "operation": "join"}));
    let cut = json!({"corner": [10, from, -1], "length": 40, "width": 60.0 - from, "height": 40, "operation": "cut", "name": "Cut"});
    run(&mut s, "solid.box", cut);
    for (command, params) in steps {
        run(&mut s, command, params.clone());
    }
    run(&mut s, "solid.fillet", json!({"edges": [[x, 1500f64.sqrt(), 12.5]], "radius": 1}));
    s.refresh();
    assert_eq!(failures(&s), Vec::<String>::new());
    let picked = total_volume(&mut s);
    let round = std::sync::Arc::make_mut(&mut s.doc).features.last_mut().unwrap();
    let FeatureKind::Fillet { body, .. } = &mut round.kind else { panic!("no fillet: {:?}", round.kind) };
    *body = None;
    assert!(round.edge_names[0].contains("F2:side:c1"), "{:?}", round.edge_names);
    round.edge_names = vec![old.into()];
    s.refresh();
    (s, picked)
}

/// An old wall name finds the edge when it is the only one between the wall and the cut: on the
/// disc alone, with a second body in the design, and on a copy of the disc. In the last two a slab
/// on top has taken the last face still named after the extrude the wall was named after.
#[test]
fn an_old_wall_name_finds_the_one_edge_it_can_mean() {
    let slab = ("solid.extrude", json!({"face": [-10, 0, 25], "distance": 5, "operation": "join"}));
    let beside = [slab.clone(), ("solid.box", json!({"corner": [100, 0, 0], "length": 9, "width": 9, "height": 9, "operation": "new"}))];
    let copied = [slab, ("solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 200}))];
    for (what, steps, x, old) in [
        ("alone", &[][..], 10.0, "F4:side:c1|F5:-x"),
        ("beside another body", &beside[..], 10.0, "F4:side:c1#[F5:-x]|F5:-x"),
        ("on a copy", &copied[..], 210.0, "F4:side:c1#[F5:-x]@F8.1|F5:-x@F8.1"),
    ] {
        let (mut s, picked) = cut_disc_rounded_by_an_old_name(0.0, steps, x, old);
        assert_eq!(failures(&s), Vec::<String>::new(), "{what}");
        let found = total_volume(&mut s);
        assert!((found - picked).abs() < 1e-9 * picked, "{what}: {found} against {picked}");
    }
}

/// The round asks for its edge again where the old name could mean two edges (the disc cut right
/// across), and where the edge has moved off the point it was picked at. It never takes another.
#[test]
fn an_old_wall_name_never_lands_on_another_edge() {
    let (old, lost) = ("F4:side:c1|F5:-x", "the reference `F4:side:c1|F5:-x` no longer exists as it was picked; reselect it");
    let (two, _) = cut_disc_rounded_by_an_old_name(-60.0, &[], 10.0, old);
    let refused = failures(&two);
    assert!(refused.len() == 1 && refused[0].contains(lost), "two edges fit: {refused:?}");

    let (mut moved, _) = cut_disc_rounded_by_an_old_name(0.0, &[], 10.0, old);
    assert_eq!(failures(&moved), Vec::<String>::new());
    run(&mut moved, "timeline.edit", json!({"feature": "Cut", "set": {"corner": [15, 0, -1]}}));
    moved.refresh();
    let refused = failures(&moved);
    assert!(refused.len() == 1 && refused[0].contains(lost), "the edge moved off its pick: {refused:?}");
}

/// #13704: a capsule end (a cylinder r 5, 10 high, under a half ball r 5) shelled inward and
/// open at its dome keeps the dome up to where the inner wall meets it, and rebuilds as the
/// wall changes. The inner wall, r 5 - t, meets the dome h = sqrt(25 - (5 - t)^2) above the
/// dome's base, so the body's top is at 10 + h and its volume
/// 1000 pi / 3 - pi (5 - t)^2 (10 - t + h) - pi (5 - h)^2 (10 + h) / 3: 124 pi at 1 mm,
/// 662 pi / 3 at 2 mm. It was cut flat at the dome's base (top at 10). The dome's zone that
/// stays is a face of the body: a point on it picks a sphere face of area 30 pi at 1 mm.
#[test]
fn a_capsule_shelled_open_at_its_dome_keeps_the_dome_up_to_its_inner_wall() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 15], [0, 0], [5, 0], [5, 10]]}));
    let through = [5.0 * (PI / 4.0).det_cos(), 10.0 + 5.0 * (PI / 4.0).det_sin()];
    run(&mut s, "sketch.arc.three_point", json!({"start": [5, 10], "through": through, "end": [0, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "y", "body_name": "Cap"}));
    run(&mut s, "parameters.add", json!({"name": "wall", "expression": "1 mm"}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 15]], "thickness": "wall", "direction": "inside", "tangent_chain": false}));
    for (wall, volume, top) in [("1 mm", 124.0 * PI, 13.0), ("2 mm", 662.0 * PI / 3.0, 14.0), ("1 mm", 124.0 * PI, 13.0)] {
        run(&mut s, "parameters.change", json!({"name": "wall", "expression": wall}));
        let (v, t) = volume_and_top(&mut s);
        assert!(s.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()), "{wall}: {:?}", s.model.results);
        assert!((v - volume).abs() < 1e-6 * volume && (t - top).abs() < 1e-6, "wall {wall}: {v} {t}");
    }
    // a point of the dome's zone, 1.5 above its base
    let measured = run(&mut s, "inspect.measure", json!({"items": [{"type": "face", "body": "Cap", "point": [22.75_f64.sqrt(), 0, 11.5]}]}));
    let zone = &measured["items"][0];
    // the zone of a sphere r 5 between two parallels 3 apart: 2 pi 5 3
    assert!(zone["surface"] == "sphere" && (zone["area_mm2"].as_f64().unwrap() - 30.0 * PI).abs() < 1e-6, "{measured}");
}

/// Two boxes touching flush at Y=0: "Big" (40 × 30 × 20 from the origin, made first) and
/// "Small" (10 × 10 × 5 in front of it). Their end faces at Y=0 coincide where Small's lies.
fn flush_boxes(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Big"}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [10, -10, 5], "operation": "new", "body_name": "Small"}));
}

/// The exact volume of the body called `name`, after a rebuild.
fn body_volume(s: &mut Session, name: &str) -> f64 {
    s.refresh();
    let state = s.model.state();
    let b = state.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    solidcraft_kernel::measure(&b.body).unwrap().volume
}

#[test]
fn transform_face_raises_one_named_cap_and_survives_undo_redo_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    let before = s.model.state();
    let block = before.body("Block").unwrap();
    let top = block.body.face_at_point(Vec3::new(5., 5., 10.)).unwrap().unwrap();
    let name = &solidcraft_doc::naming::face_names(block)[top];
    for pick in [json!([5, 5, 10]), json!(name)] {
        let mut s = Session::new(s.doc.as_ref().clone());
        let out = run(&mut s, "solid.transform_face", json!({"body":"Block","face":pick,"translate":[0,0,2]}));
        assert!(out["error"].is_null(), "{out}");
        let f = s.doc.feature(out["feature"].as_u64().unwrap()).unwrap();
        assert_eq!(f.face_names.as_slice(), std::slice::from_ref(name));
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!((body_volume(&mut s, "Block") - 1200.).abs() < 1e-6);
        run(&mut s, "edit.undo", json!({}));
        assert!((body_volume(&mut s, "Block") - 1000.).abs() < 1e-6);
        run(&mut s, "edit.redo", json!({}));
        assert!((body_volume(&mut s, "Block") - 1200.).abs() < 1e-6);
        let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        assert!((body_volume(&mut reopened, "Block") - 1200.).abs() < 1e-6);
    }
}

#[test]
fn transform_face_noop_on_a_fillet_reopens_from_the_saved_model() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":[[5,10,10]],"radius":1}));
    let rounded = s.model.state();
    let block = rounded.body("Block").unwrap();
    let (before, edges, turn) = block.body.rounds().expect("fillet over the box");
    let names = solidcraft_doc::naming::face_names(block);
    let cap = block.body.face_at_point(Vec3::new(5., 5., 10.)).unwrap().unwrap();
    let out = run(&mut s, "solid.transform_face", json!({"body":"Block","face":names[cap],"translate":[2,0,0]}));
    assert!(out["error"].is_null(), "{out}");

    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let (doc, cache) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let model = solidcraft_doc::Model::adopt(&doc, &cache.expect("evaluated bodies in the design")).unwrap();
    let reopened = model.state();
    let after = reopened.body("Block").unwrap();
    assert_eq!(record(&after.body), record(&block.body));
    assert_eq!(solidcraft_doc::naming::face_names(after), names);
    // The evaluator passes the original fillet through on a no-op. Its rounds still have
    // the fillet history over the sharp box, not identity history over the rounded one.
    let (sharp, restored_edges, restored_turn) = after.body.rounds().unwrap();
    assert_eq!(record(sharp), record(before));
    assert_eq!(restored_edges, edges);
    assert_eq!(restored_turn, turn);
    assert_eq!(after.body.history(), block.body.history());
}

#[test]
fn transform_face_requires_an_unambiguous_owner() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    let before = s.doc.to_json();
    for p in [json!({"face":[15,0,7.5],"translate":[0,2,0]}), json!({"face":[5,5,20],"body":"Small","translate":[0,0,2]})] {
        let err = s.execute("solid.transform_face", &p).expect_err("missing or wrong owner");
        assert_eq!(s.doc.to_json(), before, "{p}: {err}");
    }
    let out = run(&mut s, "solid.transform_face", json!({"body":"Small","face":[15,0,7.5],"translate":[0,2,0]}));
    assert!(out["error"].is_null(), "{out}");
    assert!((body_volume(&mut s, "Small") - 600.).abs() < 1e-6);
    assert!((body_volume(&mut s, "Big") - 24000.).abs() < 1e-6);

    // A refused retrim keeps the input to that step, not the original 500 mm³ box.
    // Test change (the port coordinator's ruling, 2026-12-24): main looks for "edge", a word of
    // solidcore's refusal; the message is ours. The box is 10 + 2 = 12 deep there, so its end moved
    // back by 12 or 13 sweeps all of it. Moved back by 11 it leaves 1 of the 12: 10 x 1 x 5.
    for back in [-13, -12] {
        let error = s.execute("solid.transform_face", &json!({"body":"Small","face":[15,2,7.5],"translate":[0,back,0]})).unwrap_err();
        assert!(error.to_string().contains("nothing of the body would be left"), "{back}: {error}");
        assert!((body_volume(&mut s, "Small") - 600.).abs() < 1e-6);
        assert!((body_volume(&mut s, "Big") - 24000.).abs() < 1e-6);
    }
    run(&mut s, "solid.transform_face", json!({"body":"Small","face":[15,2,7.5],"translate":[0,-11,0]}));
    assert!((body_volume(&mut s, "Small") - 50.).abs() < 1e-6);
    assert!((body_volume(&mut s, "Big") - 24000.).abs() < 1e-6);
}

/// A cap r 30, 20 high, with a round groove (torus 15 / 2) in its top. The face inside the groove
/// keeps the top's own name, as the groove is all it has beside it. Offset Face moves the faces
/// picked and no other, when it is made, edited, picked again and opened again.
#[test]
fn offset_face_inside_a_round_groove_moves_only_the_faces_picked() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 20, "operation": "new", "body_name": "Cap"}));
    run(&mut s, "solid.torus", json!({"center": [0, 0, 20], "major": 15, "minor": 2, "operation": "cut"}));
    let before = s.doc.as_ref().clone();
    let whole = body_volume(&mut s, "Cap");
    // A layer z = 0 to d under the top, inside or outside the groove r = 15 -+ sqrt(4 - z^2).
    let pi = std::f64::consts::PI;
    let layer = |d: f64, side: f64| {
        let root = (d * (4.0 - d * d).sqrt() + 4.0 * (d / 2.0).det_asin()) / 2.0;
        pi * (229.0 * d - d * d * d / 3.0 + side * 30.0 * root)
    };
    let inside = |d: f64| layer(d, -1.0);
    let outside = |d: f64| pi * 900.0 * d - layer(d, 1.0);
    let check = |s: &mut Session, taken: f64, what: &str| {
        let got = whole - body_volume(s, "Cap");
        assert_eq!(failures(s), Vec::<String>::new(), "{what}");
        assert!((got - taken).abs() < 1e-3, "{what}: {got} mm³ taken, by hand {taken}");
    };
    run(&mut s, "solid.offset_face", json!({"body": "Cap", "faces": [[1, 1, 20]], "distance": -1, "name": "Lower"}));
    check(&mut s, inside(1.0), "the face inside");
    run(&mut s, "timeline.edit", json!({"feature": "Lower", "set": {"distance": "-0.5"}}));
    check(&mut s, inside(0.5), "another distance");
    let mut opened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut opened, inside(0.5), "opened again");
    run(&mut s, "timeline.edit", json!({"feature": "Lower", "set": {"faces": [[25, 0, 20]]}}));
    check(&mut s, outside(0.5), "the face outside");
    run(&mut s, "timeline.edit", json!({"feature": "Lower", "set": {"faces": [[1, 1, 20], [25, 0, 20]]}}));
    check(&mut s, inside(0.5) + outside(0.5), "both faces");
    run(&mut s, "timeline.edit", json!({"feature": "Lower", "set": {"faces": [[1, 1, 20]]}}));
    check(&mut s, inside(0.5), "the face inside, picked again");
    // Added to the cap from a definition with the marker and without names (as `timeline.inspect`
    // gives it), with the same pick, then with both: the marker follows the picks.
    for (faces, taken) in [(json!([[1, 1, 20]]), inside(0.5)), (json!([[1, 1, 20], [25, 0, 20]]), inside(0.5) + outside(0.5))] {
        let lone = faces.as_array().unwrap().len() == 1;
        let definition = json!({"type": "offset_face", "name": "Lower", "body": "Cap", "distance": "-0.5", "faces": faces, "piece_face_names": true});
        let mut added = Session::new(before.clone());
        run(&mut added, "timeline.add", json!({"feature": definition}));
        check(&mut added, taken, "added from its definition");
        assert_eq!(added.doc.features.last().unwrap().piece_face_names, lone, "only the lone piece is marked");
    }
    // A mirrored copy of the cap with its Offset Face lowers the same face.
    let features = json!([s.doc.features[0].name, s.doc.features[1].name, "Lower"]);
    run(&mut s, "solid.mirror", json!({"features": features, "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}}));
    check(&mut s, inside(0.5), "the cap beside its copy");
    let total = total_volume(&mut s);
    assert!((total - 2.0 * (whole - inside(0.5))).abs() < 2e-3, "the cap and its mirrored copy: {total}");
}

/// A 3.5 mm boss on a plate with a coaxial 1.75 mm through bore. The plate makes the display
/// chord tolerance large compared with a pick 0.05 mm from either circular rim of its end.
fn annular_boss(s: &mut Session) {
    run(s, "solid.box", json!({"length": 100, "width": 100, "height": 5, "corner": [-50, -50, -5], "body_name": "Boss"}));
    run(s, "solid.cylinder", json!({"radius": 3.5, "height": 10, "operation": "join"}));
    run(s, "solid.cylinder", json!({"base": [0, 0, -6], "radius": 1.75, "height": 17, "operation": "cut"}));
}

#[test]
fn offset_face_near_annular_rims_keeps_the_end_face_name_and_body() {
    let mut s = Session::default();
    annular_boss(&mut s);
    let before = s.doc.as_ref().clone();
    let state = s.model.state();
    let boss = state.body("Boss").unwrap();
    let end = boss.body.face_at_point(Vec3::new(2.625, 0.0, 10.0)).unwrap().unwrap();
    let name = solidcraft_doc::naming::face_names(boss)[end].clone();
    run(&mut s, "solid.offset_face", json!({"faces": [[2.625, 0, 10]], "body": "Boss", "distance": 4}));
    let expected = record(&s.model.state().body("Boss").unwrap().body);
    // Plate less its bore, plus the annular boss extended from 10 to 14 mm.
    let want = annular_samples::plate_and_extended_boss_volume();
    assert!((body_volume(&mut s, "Boss") - want).abs() < want * 1e-7);
    let mut picks = vec![json!(name), json!([2.625, 0, 10.0 + boss.body.tolerance() * 0.5])];
    picks.extend(annular_samples::rim_points(10.0).into_iter().map(|point| json!(point)));
    for pick in picks {
        let mut s = Session::new(before.clone());
        let out = run(&mut s, "solid.offset_face", json!({"faces": [pick], "body": "Boss", "distance": 4}));
        let feature = s.doc.feature(out["feature"].as_u64().unwrap()).unwrap();
        assert_eq!(feature.face_names, std::slice::from_ref(&name), "{pick}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{pick}: {:?}", s.model.results);
        assert_eq!(record(&s.model.state().body("Boss").unwrap().body), expected, "{pick}");
        // Reopening exercises the persistent name captured from a point near the rim.
        let mut reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{pick}: {:?}", reopened.model.results);
        assert_eq!(record(&reopened.model.state().body("Boss").unwrap().body), expected, "{pick}");
    }
}

#[test]
fn offset_face_refuses_a_point_far_from_the_annular_end_but_takes_one_just_off_it() {
    let mut s = Session::default();
    annular_boss(&mut s);
    let before = s.doc.as_ref().clone();
    let state = s.model.state();
    let boss = state.body("Boss").unwrap();
    let original = record(&boss.body);
    let off = 4.0 * boss.body.tolerance();
    // Just off the end face (as a point on a display triangle is) still picks it.
    let name = solidcraft_doc::naming::face_names(boss)[boss.body.face_at_point(Vec3::new(2.625, 0.0, 10.0)).unwrap().unwrap()].clone();
    let mut near = Session::new(before.clone());
    let out = run(&mut near, "solid.offset_face", json!({"faces": [[2.625, 0, 10.0 + off]], "body": "Boss", "distance": 4}));
    let feature = near.doc.feature(out["feature"].as_u64().unwrap()).unwrap();
    assert_eq!(feature.face_names, std::slice::from_ref(&name));
    // A point in the bore, or well off the boss, is far from every face and is refused.
    for point in [json!([0, 0, 10]), json!([0.5, 0, 10]), json!([2.625, 0, 15]), json!([8, 0, 10.5])] {
        let mut s = Session::new(before.clone());
        let e = s.execute("solid.offset_face", &json!({"faces": [point], "body": "Boss", "distance": 4})).unwrap_err();
        assert!(e.to_string().contains("no face at"), "{point}: {e}");
        assert_eq!(record(&s.model.state().body("Boss").unwrap().body), original, "{point}");
        assert_eq!(s.doc.features.len(), before.features.len(), "a refused pick does not add a feature");
    }
}

#[test]
fn offset_a_curved_face_by_name_or_point_and_refuse_only_points_far_from_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Cylinder"}));
    let before = s.doc.as_ref().clone();
    let state = s.model.state();
    let body = state.body("Cylinder").unwrap();
    assert!(body.display_tol() > 0.01, "the floating points are inside the display picking reach");
    let wall = body.body.face_at_point(Vec3::new(10.0, 0.0, 10.0)).unwrap().unwrap();
    let name = solidcraft_doc::naming::face_names(body)[wall].clone();
    for point in [[10.0, 0.0, 10.0], [9.99, 0.0, 10.0], [10.01, 0.0, 10.0]] {
        let mut s = Session::new(before.clone());
        run(&mut s, "solid.offset_face", json!({"faces": [point], "body": "Cylinder", "distance": 2}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{point:?}: {:?}", s.model.results);
        let state = s.model.state();
        let body = &state.body("Cylinder").unwrap().body;
        assert!(
            (0..body.face_count()).any(|f| matches!(
                solidcraft_kernel::face_surface(body, f),
                Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 12.0).abs() < 1e-6
            )),
            "{point:?}"
        );
    }
    for point in [[5.0, 0.0, 10.0], [14.0, 0.0, 10.0]] {
        let e = s.execute("solid.offset_face", &json!({"faces": [point], "body": "Cylinder", "distance": 2})).unwrap_err();
        assert!(e.to_string().contains("no face at"), "{point:?}: {e}");
        assert_eq!(s.doc.features.len(), before.features.len());
    }
    {
        let pick = json!(name);
        let mut s = Session::new(before.clone());
        run(&mut s, "solid.offset_face", json!({"faces": [pick], "body": "Cylinder", "distance": 2}));
        let state = s.model.state();
        let body = &state.body("Cylinder").unwrap().body;
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{pick}: {:?}", s.model.results);
        assert!((0..body.face_count()).any(|f| matches!(
            solidcraft_kernel::face_surface(body, f),
            Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 12.0).abs() < 1e-6
        )));
    }
}

/// A point-only pick on the face two flush boxes share (the call in #12385) warns, naming both
/// bodies and the one changed, instead of changing the first body silently.
#[test]
fn a_face_pick_on_coincident_faces_of_two_bodies_warns_and_names_them() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    // The point lies on Big's end face and on Small's: without `body` it says neither. The
    // command does what it always did (Big, first, takes it: 40 × 32 × 20), and says so.
    let out = run(&mut s, "solid.offset_face", json!({"faces": [[15, 0, 7.5]], "distance": 2}));
    let warning = out["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Big and Small") && warning.contains("Big was changed") && warning.contains("`body`"), "{out}");
    assert!((body_volume(&mut s, "Big") - 25600.0).abs() < 1e-6);
    assert!((body_volume(&mut s, "Small") - 500.0).abs() < 1e-6);
}

/// With `body` given, a pick on a shared face changes that body, shown or hidden.
#[test]
fn a_named_body_takes_a_pick_on_coincident_faces_even_when_hidden() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    // Small's end face moves 2 mm into Big's side: 10 × 12 × 5.
    run(&mut s, "solid.offset_face", json!({"faces": [[15, 0, 7.5]], "distance": 2, "body": "Small"}));
    assert!((body_volume(&mut s, "Small") - 600.0).abs() < 1e-6);
    assert!((body_volume(&mut s, "Big") - 24000.0).abs() < 1e-6);
    // A hidden body named outright is still the one changed: 40 × 32 × 20.
    run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Big"]}));
    run(&mut s, "solid.offset_face", json!({"faces": [[15, 0, 7.5]], "distance": 2, "body": "Big"}));
    assert!((body_volume(&mut s, "Big") - 25600.0).abs() < 1e-6);
    assert!((body_volume(&mut s, "Small") - 600.0).abs() < 1e-6);
}

/// The two halves of a split hold the cut face under one name, so a pick on it is on both bodies
/// and a feature cannot tell which to change. The refusal says that and names the bodies (it said
/// the reference "no longer exists as it was picked", though it was picked a moment before), and
/// `body` takes either half.
#[test]
fn a_face_pick_on_the_cut_face_of_a_split_asks_for_the_body() {
    for (command, params) in [
        ("solid.draft", json!({"faces": [[10, 17.5, 5.5]], "angle": 3, "neutral": "XY"})),
        ("solid.shell", json!({"faces": [[10, 17.5, 5.5]], "thickness": 1})),
        ("solid.offset_face", json!({"faces": [[10, 17.5, 5.5]], "distance": 1})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
        run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
        let before = s.doc.features.len();
        let refused = s.execute(command, &params).unwrap_err().to_string();
        assert!(!refused.contains("no longer exists"), "{command}: {refused}");
        assert!(refused.contains("Body1 and Body1 (1)") && refused.contains("`body`"), "{command}: {refused}");
        assert_eq!(s.doc.features.len(), before, "{command}: the refused feature is not kept");
        let mut named = params.clone();
        named["body"] = json!("Body1 (1)");
        run(&mut s, command, named);
    }
}

/// With two picks, the tie is recorded for the first only. When the pick that is lost is another
/// (here the cut face of a split part), the refusal must not blame the first pick's bodies.
#[test]
fn a_lost_second_pick_is_not_explained_by_the_first_picks_flush_bodies() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Part"}));
    run(&mut s, "solid.split_body", json!({"body": "Part", "plane": {"origin": [110, 0, 0], "normal": [1, 0, 0]}}));
    let before = s.doc.features.len();
    let refused = s.execute("solid.offset_face", &json!({"faces": [[15, 0, 7.5], [110, 10, 5]], "distance": 1})).unwrap_err().to_string();
    assert!(!refused.contains("Big and Small"), "{refused}");
    assert_eq!(s.doc.features.len(), before);
}

/// A pick on one body's own face, with several bodies in the design, saves that body in the
/// feature, so rebuilds don't depend on which body is nearest.
#[test]
fn a_face_pick_on_one_body_of_several_saves_that_body_in_the_feature() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    // Small's front face at Y=-10 belongs to Small alone.
    let out = run(&mut s, "solid.offset_face", json!({"faces": [[15, -10, 7.5]], "distance": 2}));
    let id = out["feature"].as_u64().unwrap();
    let kind = &s.doc.feature(id).unwrap().kind;
    assert_eq!(kind.face_body(), Some("Small"));
    // 10 × 12 × 5.
    assert!((body_volume(&mut s, "Small") - 600.0).abs() < 1e-6);
    assert!((body_volume(&mut s, "Big") - 24000.0).abs() < 1e-6);
}

/// A point where two round walls touch along a line is on both bodies, decided exactly.
#[test]
fn a_face_pick_where_two_round_walls_touch_on_a_line_is_on_both() {
    // Two discs touching along the line x = 10 (gears in mesh): a point there is on both walls
    // exactly, though their display meshes put it nearer one. Nothing is saved, and evaluation
    // decides as before, so the first disc (radius 10 → 12) is the one changed, and the result
    // says the pick was on both.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 5, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 5, "operation": "new", "body_name": "B"}));
    let out = run(&mut s, "solid.offset_face", json!({"faces": [[10, 0, 2.5]], "distance": 2}));
    let warning = out["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("A and B") && warning.contains("A was changed"), "{out}");
    let id = out["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(id).unwrap().kind.face_body(), None);
    assert!((body_volume(&mut s, "A") - PI * 144.0 * 5.0).abs() < 1.0);
    assert!((body_volume(&mut s, "B") - PI * 400.0 * 5.0).abs() < 1.0);
}

/// Replace Face on a flush face moves the named body, and warns when no body is named.
#[test]
fn replace_face_moves_the_named_body_of_a_flush_face_and_warns_for_an_unnamed_one() {
    let target = json!({"origin": [0, -3, 0], "normal": [0, 1, 0]});
    // Unnamed, the shared face says neither body: the planar face is still found, Big takes it
    // (its front face moves to Y=-3: 40 × 33 × 20) and the result warns.
    let mut s = Session::default();
    flush_boxes(&mut s);
    let out = run(&mut s, "solid.replace_face", json!({"faces": [[15, 0, 7.5]], "target": target}));
    let warning = out["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Big and Small") && warning.contains("`body`"), "{out}");
    assert!((body_volume(&mut s, "Big") - 26400.0).abs() < 1e-6, "{}", body_volume(&mut s, "Big"));
    assert!((body_volume(&mut s, "Small") - 500.0).abs() < 1e-6);
    // Named, Small's back face moves to Y=-3: 10 × 7 × 5.
    let mut s = Session::default();
    flush_boxes(&mut s);
    run(&mut s, "solid.replace_face", json!({"faces": [[15, 0, 7.5]], "target": target, "body": "Small"}));
    assert!((body_volume(&mut s, "Small") - 350.0).abs() < 1e-6, "{}", body_volume(&mut s, "Small"));
    assert!((body_volume(&mut s, "Big") - 24000.0).abs() < 1e-6);
}

/// Replace Face on a named body takes the named body's face, though another body has a face a
/// hair from the pick (#16871): B's top moves to z = 10.02 (30 × 20 × 10.02) whatever A is.
#[test]
fn replace_face_ignores_a_face_of_another_body_near_the_target_plane() {
    // A's height and corner: on the target plane, just past it, and half overlapping B.
    for (height, corner) in [(10.02, [0.0, 0.0, 0.0]), (10.03, [0.0, 0.0, 0.0]), (10.02, [15.0, 0.0, 0.0])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": height, "corner": corner, "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "B"}));
        let out = run(
            &mut s,
            "solid.replace_face",
            json!({"faces": [[15, 10, 10]], "target": {"origin": [0, 0, 10.02], "normal": [0, 0, 1]}, "body": "B"}),
        );
        assert!(out.get("warning").is_none_or(Value::is_null), "A {height} at {corner:?}: {out}");
        let b = body_volume(&mut s, "B");
        assert!((b - 6012.0).abs() < 1e-6, "A {height} at {corner:?}: B is {b}");
        let a = body_volume(&mut s, "A");
        assert!((a - 600.0 * height).abs() < 1e-6, "A {height} at {corner:?}: A is {a}");
    }
}

/// #18061: a face with more edges than a profile can take is refused with its edge count and the
/// limit, not "the face has no usable boundary"; a face with none keeps that message.
#[test]
fn a_face_with_too_many_edges_is_refused_with_its_count_and_the_limit() {
    let many = super::profile_edge_count("solid.extrude", 6000).unwrap_err().to_string();
    assert!(many.contains("the face has 6000 edges; a face used as a profile can have at most 5000"), "{many}");
    assert!(super::profile_edge_count("solid.extrude", 5000).is_ok());
    let none = super::profile_edge_count("solid.revolve", 0).unwrap_err().to_string();
    assert!(none.contains("the face has no usable boundary"), "{none}");
}

/// The exact volume and the extent along Z of the only body, after a rebuild.
fn volume_and_top(s: &mut Session) -> (f64, f64) {
    s.refresh();
    let state = s.model.state();
    let m = state.bodies.first().and_then(|b| solidcraft_kernel::measure(&b.body).ok());
    m.map_or((f64::NAN, f64::NAN), |m| (m.volume, m.bbox.max.z))
}

/// #20496: Offset Face with a distance of 0 leaves the face where it is, as Offset Plane does: no
/// kernel error, the body is unchanged and the feature stays in the timeline.
#[test]
fn offset_face_with_a_zero_distance_leaves_the_face_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    for d in [json!(0), json!("0 mm"), json!("5 mm - 5 mm")] {
        let features = s.doc.features.len();
        run(&mut s, "solid.offset_face", json!({"faces":[[10,10,10]],"distance":d}));
        assert_eq!(s.doc.features.len(), features + 1, "{d}");
        let (v, top) = volume_and_top(&mut s);
        assert!((v - 4000.0).abs() < 1e-6 && (top - 10.0).abs() < 1e-6, "{d}: {v} {top}");
    }
    run(&mut s, "solid.offset_face", json!({"faces":[[10,10,10]],"distance":1}));
    let (v, top) = volume_and_top(&mut s);
    assert!((v - 4400.0).abs() < 1e-6 && (top - 11.0).abs() < 1e-6, "{v} {top}");
}

/// #20496: a design whose Offset Face distance is a parameter rebuilds at every value, 0 included.
#[test]
fn offset_face_distance_parameter_can_pass_through_zero() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "0 mm"}));
    run(&mut s, "solid.offset_face", json!({"faces":[[10,10,10]],"distance":"lift"}));
    for (lift, volume, top) in [("0 mm", 4000.0, 10.0), ("2 mm", 4800.0, 12.0), ("0 mm", 4000.0, 10.0)] {
        run(&mut s, "parameters.change", json!({"name": "lift", "expression": lift}));
        let (v, t) = volume_and_top(&mut s);
        assert!((v - volume).abs() < 1e-6 && (t - top).abs() < 1e-6, "lift {lift}: {v} {t}");
    }
}

/// #22806: moving the top of a hollowed periodic-spline extrusion (2 shells: outer body and
/// closed internal void) succeeds both outward (+2) and inward (-0.5) without touching or
/// re-dropping the tightly-shrunk faces of the unmoved inner void shell.
#[test]
fn offset_face_moves_the_top_of_a_hollowed_periodic_spline_extrusion() {
    let outline = [[50.0, 0.0], [37.9, 7.57], [0.0, 9.0], [-37.9, 7.57], [-50.0, 0.0], [-32.9, -6.57], [0.0, -11.0], [32.9, -6.57]];
    for distance in [2.0_f64, -0.5_f64] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10, "operation": "new", "body_name": "Part"}));
        let (solid_volume, _) = volume_and_top(&mut s);
        let section = solid_volume / 10.0;
        run(&mut s, "solid.shell", json!({"faces": [], "thickness": 1, "body": "Part"}));
        let (hollow_volume, _) = volume_and_top(&mut s);

        run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 10]], "distance": distance, "body": "Part"}));
        s.refresh();
        assert!(
            s.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()),
            "distance {distance}: {:?}",
            s.model.results
        );
        let state = s.model.state();
        let body = &state.body("Part").unwrap().body;
        assert_eq!(body.shell_count(), 2, "distance {distance}: outer shell + closed void");
        assert_eq!(body.face_count(), 6, "distance {distance}: 3 outer + 3 inner faces");
        assert!(body.validity().is_empty(), "distance {distance}: {:?}", body.validity());

        let m = solidcraft_kernel::measure(body).unwrap();
        let expected_volume = hollow_volume + distance * section;
        assert!((m.volume - expected_volume).abs() < 1e-3, "distance {distance}: volume {} vs expected {expected_volume}", m.volume);
        if (distance - 2.0).abs() < 1e-12 {
            assert!((m.volume - 8080.997).abs() < 0.05, "outward +2 volume {}", m.volume);
        }
        assert!((m.bbox.max.z - (10.0 + distance)).abs() < 1e-5, "distance {distance}: top z {} vs {}", m.bbox.max.z, 10.0 + distance);
        assert_eq!(
            body.classify_point(Vec3::new(0.0, 0.0, 5.0)).unwrap(),
            solidcraft_kernel::PointClass::Outside,
            "distance {distance}: inner void must remain empty"
        );
        assert_eq!(
            body.classify_point(Vec3::new(0.0, 0.0, 10.0 + distance - 0.25)).unwrap(),
            solidcraft_kernel::PointClass::Inside,
            "distance {distance}: moved top wall must be solid"
        );
    }
}

#[test]
fn extruding_a_curved_face_points_to_offset_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20}));
    let features = s.doc.features.len();
    let error = s.execute("solid.extrude", &json!({"face": [10, 0, 10], "distance": 2})).unwrap_err();
    assert!(error.to_string().contains("use Offset Face"), "{error}");
    assert_eq!(s.doc.features.len(), features);
}

/// #22804: moving the flat annular face of a half-torus outward across the torus's tube seam
/// succeeds at the exact cut volume; inward continues to succeed; moving past the minor radius
/// is refused cleanly.
#[test]
fn offset_face_half_torus_flat_face_outward_inward_and_past_minor_radius() {
    let make_half_torus = || {
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": 15, "minor": 4, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, -5], "operation": "cut", "targets": ["Part"]}));
        s
    };

    // Outward (distance: 2 -> z = -2): 1 body, 2 faces, volume ≈ 3811.2411795 mm³.
    let mut outward = make_half_torus();
    run(&mut outward, "solid.offset_face", json!({"faces": [[15, 0, 0]], "distance": 2}));
    outward.refresh();
    assert!(outward.model.results.iter().all(|r| r.error.is_none()), "{:?}", outward.model.results);
    let state = outward.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Part").unwrap().body;
    assert_eq!(body.face_count(), 2);
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - 3811.2411795).abs() < 1e-3, "outward volume: {}", measured.volume);

    // Inward (distance: -2 -> z = +2): 1 body, 2 faces, volume ≈ 926.1689330 mm³.
    let mut inward = make_half_torus();
    run(&mut inward, "solid.offset_face", json!({"faces": [[15, 0, 0]], "distance": -2}));
    inward.refresh();
    assert!(inward.model.results.iter().all(|r| r.error.is_none()), "{:?}", inward.model.results);
    let state = inward.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Part").unwrap().body;
    assert_eq!(body.face_count(), 2);
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - 926.1689330).abs() < 1e-3, "inward volume: {}", measured.volume);

    // Past the minor radius (distance: 5 > 4): refused cleanly.
    let mut past = make_half_torus();
    let err = past.execute("solid.offset_face", &json!({"faces": [[15, 0, 0]], "distance": 5})).unwrap_err();
    assert!(!err.to_string().is_empty(), "expected refusal for distance past minor radius");
}

/// #29694: the flat face of a half torus (R 30, r 8) with a Ø1.9 notch 4 deep across its outer rim
/// (centre (0, 38), the rim at r 38): where the flat face, the torus and the notch's wall meet, a
/// torus at a corner had no bound, so every move was refused. From 1.9 on, the torus and the notch's
/// wall, extended to meet the moved face, meet in a closed loop whose seam lies on the notch's edge:
/// the edge was not trimmed across it and was refused as a gap. Moved by `d` the face is at z = -d
/// and the notch reaches it: the torus above z = -d, 4 pi R int sqrt(r² - z²) dz, less the notch
/// from z = -d to 4 within the tube, integrated in the radius about the axis (by hand, tanh-sinh).
#[test]
fn offset_face_moves_a_half_torus_flat_face_with_a_notch_across_its_rim() {
    for (d, want) in [
        (1.0, 21953.028073539),
        (0.5, 20452.624125403),
        (-0.5, 17440.060047098),
        (-2.0, 12980.421143167),
        (1.9, 24619.864627715),
        (3.2, 28330.161219330),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": 30, "minor": 8, "operation": "new", "body_name": "Part"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 80, "width": 80, "height": 10, "corner": [-40, -40, -10], "operation": "cut", "targets": ["Part"]}),
        );
        run(&mut s, "solid.cylinder", json!({"radius": 0.95, "height": 4, "base": [0, 38, 0], "axis": "Z", "operation": "cut", "targets": ["Part"]}));
        run(&mut s, "solid.offset_face", json!({"faces": [[30, 0, 0]], "distance": d}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{d}");
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - want).abs() < 1e-6, "{d}: {v} vs {want}");
    }
}

/// Offset Face on a face that lies in one plane with another face of the body and touches it at one
/// corner only. A 10 x 5 x 2 plate on z 2..4 with a 9 x 5 x 2 plate behind it (y 5..10) and a
/// 4 x 5 x 2 boss under it (x 5..9): the boss's back face (y = 5, x 5..9, z 0..2) and the strip of
/// the front plate's back face beside the rear plate (y = 5, x 9..10, z 2..4) touch at (9, 5, 2).
/// Moving either in 0.2 parts them there; it was refused as no manifold solid. The volumes:
/// 100 + 90 + 40 = 230 less the slab moved through, 4 x 2 x 0.2 = 1.6 for the boss's back face and
/// 1 x 2 x 0.2 = 0.4 for the strip.
#[test]
fn offset_face_parts_a_face_from_a_coplanar_face_it_touches_at_one_corner() {
    for (face, want) in [([7.0, 5.0, 1.0], 228.4), ([9.5, 5.0, 3.0], 229.6)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 2], "length": 10, "width": 5, "height": 2, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"corner": [0, 5, 2], "length": 9, "width": 5, "height": 2, "operation": "join", "targets": ["Part"]}));
        run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 4, "width": 5, "height": 2, "operation": "join", "targets": ["Part"]}));
        run(&mut s, "solid.offset_face", json!({"faces": [face], "distance": -0.2}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{face:?}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{face:?}");
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - want).abs() < want * 1e-9, "{face:?}: {v} vs {want}");
    }
}

/// Offset Face on a wall of a boss whose corner meets the corner of a notch, so that the face both
/// stand on passes through that corner twice. A 20 x 20 x 2 plate on z 0..2 with its x > 0, y < 0
/// quarter cut away, and a 5 x 5 x 2 boss under it (x -5..0, y 0..5, z -2..0): the boss's corner
/// is the notch's at (0, 0, 0). Moving either of the boss's walls there (x = 0 or y = 0) in 0.2
/// takes the boss's corner off the notch's, whose walls stay; it was refused (an edge of the
/// notch ending off its vertex). The volume: 300 + 300 + 50 = 650 less 5 x 2 x 0.2 = 2.
#[test]
fn offset_face_moves_a_boss_wall_off_a_notch_corner_it_shares() {
    for face in [[0.0, 2.5, -1.0], [-2.5, 0.0, -1.0]] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 20, "width": 10, "height": 2, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 10, "width": 10, "height": 2, "operation": "join", "targets": ["Part"]}));
        run(&mut s, "solid.box", json!({"corner": [-5, 0, -2], "length": 5, "width": 5, "height": 2, "operation": "join", "targets": ["Part"]}));
        run(&mut s, "solid.offset_face", json!({"faces": [face], "distance": -0.2}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{face:?}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{face:?}");
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - 648.0).abs() < 648.0 * 1e-9, "{face:?}: {v} vs 648");
    }
}

/// Offset Face on a cone's top that carries two bosses side by side: the bosses' walls are
/// cylinders whose axes, read back from the body, differ in their last bits, and where the
/// walls meet beside the top their radical plane was not certified and the move was refused.
/// A cone r 25 to 10 over 50 with two Ø2.4 x 2.4 bosses at (8, ±y); the top moved up 1.2 is
/// the frustum to 51.2 (r 9.64 there) plus the two bosses now 1.2 tall:
/// pi 51.2 / 3 (25² + 25 x 9.64 + 9.64²) + 2 x 1.2 x pi 1.2², whether the bosses stand a little
/// over the modelling tolerance apart, at it, closer, touch, or overlap by it.
/// #29695's own rows on a cylinder: r 20 and 60 high with two Ø4.8 x 4.8 bosses at (8, ±y), 0.00001
/// apart or overlapping by 0.00001, the top moved up 2.4 (the bosses now 2.4 tall): pi 400 x 62.4 +
/// 2 pi 2.4² x 2.4 = 78501.01138728768 mm³.
/// Where the bosses overlap by 0.00001 they share a lens (5.5e-8 mm³ on the cone, 1.57e-7 on the
/// cylinder: about 1e-12 and 2e-12 of the volume), far under the 1e-9 relative bound, so these
/// rows assert that the part builds at its volume, not the lens.
#[test]
fn offset_face_moves_a_cone_top_with_two_bosses_a_tolerance_apart() {
    let r = 1.2_f64;
    let top = 25.0 - 0.3 * 51.2;
    let want = PI * 51.2 / 3.0 * (625.0 + 25.0 * top + top * top) + 2.0 * 1.2 * PI * r * r;
    let bosses = |y: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.cone", json!({"radius": 25, "top_radius": 10, "height": 50, "base": [0, 0, 0], "operation": "new", "body_name": "Part"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": r, "height": 2.4, "base": [8, -y, 50], "axis": "Z", "operation": "join", "targets": ["Part"]}),
        );
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 2.4, "base": [8, y, 50], "axis": "Z", "operation": "join", "targets": ["Part"]}));
        s
    };
    for y in [1.200006, 1.200005, 1.200004, 1.2, 1.199995] {
        let mut s = bosses(y);
        run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 50]], "distance": 1.2}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{y}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{y}");
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - want).abs() < want * 1e-9, "{y}: {v} vs {want}");
    }
    for y in [2.400005, 2.399995] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
        for side in [-y, y] {
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 2.4, "height": 4.8, "base": [8, side, 60], "axis": "Z", "operation": "join", "targets": ["Part"]}),
            );
        }
        run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 60]], "distance": 2.4}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "cylinder {y}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "cylinder {y}");
        let want = PI * 400.0 * 62.4 + 2.0 * PI * 2.4 * 2.4 * 2.4;
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - want).abs() < want * 1e-9, "cylinder {y}: {v} vs {want}");
    }
}

/// #26099: a cylinder wall moved inward past two tiny notches beside a plug (a pocket at
/// (0, 20) cut from the base, a plug at (0, 19.4) joined there) closes the notches where the
/// wall reaches their corners, r = sqrt(397.2416), and goes on; it was refused (an edge of
/// its offset closing to nothing). Past the notches the body is the wall at r 20 + d plus
/// the plug: V = 11.2 pi R^2 + 8.4 (pi 3.04^2 - lens(R, 3.04, 19.4)).
#[test]
fn offset_face_moves_a_wall_in_past_a_tiny_notch_beside_a_plug() {
    let lens = |big: f64, r: f64, d: f64| {
        big * big * ((d * d + big * big - r * r) / (2.0 * d * big)).det_acos() + r * r * ((d * d + r * r - big * big) / (2.0 * d * r)).det_acos()
            - 0.5 * ((-d + r + big) * (d + r - big) * (d - r + big) * (d + r + big)).sqrt()
    };
    for distance in [-0.5, -0.08] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 2.9], "radius": 20, "height": 11.2, "axis": "Z", "operation": "new", "body_name": "Part"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 20, 2.9], "radius": 3.04, "height": 8.4, "axis": "Z", "operation": "cut", "targets": ["Part"]}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 19.4, 2.9], "radius": 3.04, "height": 8.4, "axis": "Z", "operation": "join", "targets": ["Part"]}),
        );
        run(&mut s, "solid.offset_face", json!({"faces": [[0, 20, 12.7]], "distance": distance}));
        s.refresh();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{distance}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{distance}");
        let big = 20.0 + distance;
        let expected = 11.2 * std::f64::consts::PI * big * big + 8.4 * (std::f64::consts::PI * 3.04 * 3.04 - lens(big, 3.04, 19.4));
        let v = solidcraft_kernel::measure(&state.body("Part").unwrap().body).unwrap().volume;
        assert!((v - expected).abs() < expected * 1e-9, "{distance}: {v} vs {expected}");
    }
}

/// #22808: timing benchmark for moving the top face of a periodic spline extrusion with a
/// rounded top edge (`cargo test --release -p solidcraft-engine bench_issue_22808_offset_face_rounded_spline -- --ignored --nocapture`).
#[test]
#[ignore = "timing benchmark for #22808"]
fn bench_issue_22808_offset_face_rounded_spline() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({
            "points": [[30, 0], [20, 15], [0, 20], [-20, 15], [-30, 0], [-20, -15], [0, -20], [20, -15]],
            "periodic": true
        }),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 20, "operation": "new", "body_name": "Part"}));
    let (v_extrude, top_extrude) = volume_and_top(&mut s);
    assert!((top_extrude - 20.0).abs() < 1e-4, "extrude top {top_extrude}");
    let base_area = v_extrude / 20.0;

    let t_fillet = std::time::Instant::now();
    run(&mut s, "solid.fillet", json!({"edges": [[0, -20, 20]], "radius": 2}));
    let fillet_ms = t_fillet.elapsed().as_secs_f64() * 1000.0;
    let (v_fillet, top_fillet) = volume_and_top(&mut s);
    assert!((top_fillet - 20.0).abs() < 1e-4, "fillet top {top_fillet}");

    let t_offset = std::time::Instant::now();
    run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 20]], "distance": 2}));
    let offset_ms = t_offset.elapsed().as_secs_f64() * 1000.0;
    let (v_offset, top_offset) = volume_and_top(&mut s);

    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((top_offset - 22.0).abs() < 1e-4, "offset top {top_offset}");
    let expected_vol = v_fillet + 2.0 * base_area;
    assert!((v_offset - expected_vol).abs() < expected_vol * 1e-4, "volume {v_offset} vs expected {expected_vol}");
    eprintln!("issue #22808 rounded periodic spline: fillet={fillet_ms:.1} ms, offset_face={offset_ms:.1} ms, vol={v_offset:.3}");
}

/// The area the disc of radius `r` round (12, 0) shares with the 20 mm square round the origin:
/// the integral over x of the disc's chord there, cut to the square's 20 mm (Simpson's rule on
/// 200 000 steps; the kink where the chord reaches 20 mm leaves an error far below 1e-6 mm2).
fn disc_on_square(r: f64) -> f64 {
    let (a, b) = ((12.0 - r).max(-10.0), (12.0 + r).min(10.0));
    if b <= a {
        return 0.0;
    }
    let chord = |x: f64| (2.0 * (r * r - (x - 12.0) * (x - 12.0)).max(0.0).sqrt()).min(20.0);
    let n = 200_000;
    let h = (b - a) / n as f64;
    let sum: f64 = (0..=n)
        .map(|k| {
            chord(a + k as f64 * h)
                * if k == 0 || k == n {
                    1.0
                } else if k % 2 == 1 {
                    4.0
                } else {
                    2.0
                }
        })
        .sum();
    sum * h / 3.0
}

/// A 20 mm cube (z 0…20) joined with a 30 mm tall cylinder of diameter `d` round (12, 0), whose
/// top cap and the bottom face are then both face-extruded 5 mm (the bottom outward, to z −5).
fn cube_and_crossing_cylinder(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "d", "expression": "8 mm"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 20}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.circle.center", json!({"center": [12, 0], "radius": "d/2"}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 30, "operation": "join"}));
    run(s, "solid.extrude", json!({"face": [12, 0, 30], "distance": 5, "operation": "join"}));
    run(s, "solid.extrude", json!({"face": [0, 0, 0], "distance": 5, "operation": "join", "name": "Bottom pad"}));
}

/// What [`cube_and_crossing_cylinder`] builds at diameter `d`: the cube (8000) and the cylinder
/// (30 A) less what they share over the cube's 20 mm (20 O), the 5 mm pad on the cylinder's cap
/// (5 A) and the 5 mm pad on the bottom face, the square and the disc less what they share
/// (5 (400 + A − O)); 10000 + 40 A − 25 O in all. A disc clear of the square leaves the bottom
/// face the square alone, the cylinder's own bottom being another face: 10000 + 35 A.
fn cube_and_crossing_cylinder_volume(d: f64) -> f64 {
    let r = d / 2.0;
    let disc = PI * r * r;
    let shared = disc_on_square(r);
    if shared == 0.0 { 10_000.0 + 35.0 * disc } else { 10_000.0 + 40.0 * disc - 25.0 * shared }
}

#[test]
fn a_face_extrude_keeps_the_whole_face_when_a_parameter_changes_its_edges() {
    let mut s = Session::default();
    cube_and_crossing_cylinder(&mut s);
    let pad = s.doc.features.iter().find(|f| f.name == "Bottom pad").unwrap();
    let FeatureKind::Extrude { sketch, profiles, .. } = &pad.kind else { panic!("extrude") };
    let sketch = sketch.0;
    // Saved as the face it was made from, not the curve ids its outline has now.
    let link = s.doc.sketch(sketch).unwrap().links.iter().find(|link| link.auto_face).unwrap().id.clone();
    assert_eq!(profiles, &solidcraft_doc::ProfileSel::LinkedFaces { links: vec![link] });
    // 24 and more: the circle crosses three sides of the square, so the bottom face has more
    // edges and its projection new curve ids. 2: the disc is clear of the square.
    for d in [24.0, 30.0, 34.0, 40.0, 2.0, 12.0, 8.0] {
        run(&mut s, "parameters.change", json!({"name": "d", "expression": format!("{d} mm")}));
        s.refresh();
        let pad = s.model.results.iter().find(|result| result.name == "Bottom pad").unwrap();
        assert!(pad.error.is_none() && pad.warning.is_none(), "d = {d}: {:?}", pad);
        let state = s.model.state();
        let got: f64 = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
        let want = cube_and_crossing_cylinder_volume(d);
        assert!((got - want).abs() < want * 1e-6, "d = {d}: {got} vs {want}");
        // The pad is under the whole face: under the square, and under the disc where it crosses.
        assert!(state.bodies.iter().any(|b| b.body.classify_point(Vec3::new(-9.0, -9.0, -4.0)).unwrap() == solidcraft_kernel::PointClass::Inside));
    }
}

#[test]
fn an_older_face_extrude_saved_by_its_outline_curves_opens_as_the_whole_face() {
    let mut s = Session::default();
    cube_and_crossing_cylinder(&mut s);
    let index = s.doc.features.iter().position(|f| f.name == "Bottom pad").unwrap();
    let FeatureKind::Extrude { sketch, .. } = &s.doc.features[index].kind else { panic!("extrude") };
    let sk = s.doc.sketch(sketch.0).unwrap();
    // How builds before saved it: the outline's curve ids.
    let curves: Vec<String> = sk.curves.iter().map(|curve| curve.id.clone()).collect();
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    file["features"][index]["profiles"] = json!({"type": "curves", "loops": [curves]});
    // A file of the format this change is in, with every other change of that format and without
    // this one: while it is pending that is the format dev builds write, after a release folds it
    // the folded number (running the format's other steps too would rewrite this build's output).
    let formats = &solidcraft_doc::format::DESIGN.formats;
    let change = "face-extrude-whole-face";
    let (version, parts) = formats
        .folded
        .iter()
        .copied()
        .find(|(_, parts)| parts.iter().any(|part| part.name == change))
        .unwrap_or((formats.current(), formats.pending));
    let others: Vec<&str> = parts.iter().map(|part| part.name).filter(|name| *name != change).collect();
    file["format"] = json!(solidcraft_doc::format::format_string(version));
    file["format_pending"] = json!(others);
    let mut reopened = Session::new(Document::from_json(&file.to_string()).unwrap());
    let FeatureKind::Extrude { profiles, .. } = &reopened.doc.features[index].kind else { panic!("extrude") };
    assert!(matches!(profiles, solidcraft_doc::ProfileSel::LinkedFaces { .. }), "{profiles:?}");
    run(&mut reopened, "parameters.change", json!({"name": "d", "expression": "30 mm"}));
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|result| result.name != "Bottom pad" || result.error.is_none() && result.warning.is_none()));
    let got: f64 = reopened.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    let want = cube_and_crossing_cylinder_volume(30.0);
    assert!((got - want).abs() < want * 1e-6, "{got} vs {want}");
}

/// Test change (the owner's ruling 3, scx PF2957 slice 1, gate 764; PF3404, gate 778). The test
/// split the cylinder off the slab by shrinking it to d = 40, where it touched the slab along the
/// line x = 50 alone. Whether such a touch joins depends on scx's line-meet ruling (at gate 778 it
/// is two shells sharing the edge, asserted below), so the piece is now split off by a cut, as a cut leaving
/// pieces does under ruling B: a box x 40…55, y −60…−60 + w, z −10…20, made after the join and
/// before the pads. At w = 20 it only notches the slab's corner (x 40…50, y −50…−40, 1000 mm³),
/// clear of the cylinder (y −30…30); at w = 120 it cuts right through between the slab and the
/// cylinder, so the cylinder's side beyond x = 55 is a piece of its own, which the pads must
/// follow. The box starts at x = 40, where the cylinder (radius 30 round x = 70) only begins, so
/// the slab's piece keeps no sliver of either cap: the slab, the larger piece at the cut, keeps
/// the name Body1 yet holds none of the pads' face, and the pads stay on their face only by
/// following it into Body1 (1), not by the order the pieces are named in.
#[test]
fn a_face_attachment_follows_its_face_into_the_piece_a_join_splits_off() {
    // A 100 x 100 x 10 slab (x and y −50…50) and a cylinder of diameter d round (70, 0), z −10…20,
    // joined, a cut of width w; both of the cylinder's caps then face-extruded 5 mm outward.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "60 mm"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"}));
    run(&mut s, "sketch.create", json!({"plane": "Mid"}));
    run(&mut s, "sketch.circle.center", json!({"center": [70, 0], "radius": "d/2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 15, "width": "w", "height": 30, "corner": [40, -60, -10], "operation": "cut", "targets": ["Body1"]}));
    let top = run(&mut s, "solid.extrude", json!({"face": [70, 0, 20], "distance": 5, "operation": "join", "name": "Top pad"}))["feature"]
        .as_u64()
        .unwrap();
    let bottom = run(&mut s, "solid.extrude", json!({"face": [70, 0, -10], "distance": 5, "operation": "join", "name": "Bottom pad"}))["feature"]
        .as_u64()
        .unwrap();
    let sketch_of = |s: &Session, id: u64| match s.doc.feature(id).unwrap().kind {
        FeatureKind::Extrude { sketch, .. } => sketch.0,
        _ => panic!("extrude"),
    };
    let sketches = [sketch_of(&s, top), sketch_of(&s, bottom)];
    let total = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    // The segment of the circle of radius 30 beyond a chord `a` from its centre.
    let segment = |a: f64| 900.0 * (a / 30.0).det_acos() - a * (900.0 - a * a).sqrt();
    // d = 60: the disc (A = 900 pi) overlaps the slab's x ≤ 50 in a segment 20 from its centre,
    // O = 900 acos(2/3) − 20 sqrt(500). Slab 100000, cylinder 30 A less the 10 O inside the
    // slab, two pads 5 A each: 100000 + 40 A − 10 O, less the 1000 the cut notches.
    let a = 900.0 * PI;
    let o = 900.0 * (2.0f64 / 3.0).det_acos() - 20.0 * 500.0f64.sqrt();
    s.refresh();
    let joined = 100_000.0 + 40.0 * a - 10.0 * o - 1000.0;
    assert!((total(&s) - joined).abs() < joined * 1e-6, "{} vs {joined}", total(&s));
    // d = 40: the cylinder touches the slab along the line x = 50 alone. Test change (scx PF3404,
    // gate 778; scx's PF3639 answer, the line-meet ruling): a free cylinder touching a slab only
    // along one line is two shells sharing that edge, its crevice closed into one solid only where
    // the pieces also meet elsewhere, so two bodies (as solidcore gave). The volume is the slab
    // less the notch, 99000, and the cylinder with its pads, 40 (400 pi).
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "40 mm"}));
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 2, "a line touch alone is two shells sharing the edge");
    let touching = 99_000.0 + 40.0 * 400.0 * PI;
    assert!((total(&s) - touching).abs() < touching * 1e-6, "{} vs {touching}", total(&s));
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "60 mm"}));
    // w = 120: the cut parts the cylinder beyond x = 55 (15 from its centre) from the slab.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "120 mm"}));
    s.refresh();
    for id in sketches {
        let result = s.model.results.iter().find(|r| r.id == id).unwrap();
        assert!(result.error.is_none(), "{:?}", result);
    }
    // Each pad joins the piece its cap is on, as one made on it afresh would: no stray piece.
    for id in [top, bottom] {
        let result = s.model.results.iter().find(|r| r.id == id).unwrap();
        assert!(result.error.is_none() && result.warning.is_none(), "{:?}", result);
    }
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // One piece keeps the body's name, the other is named after it, as a cut's pieces are; the
    // cylinder's piece is the one beyond the cut (x ≥ 55).
    assert!(names.contains(&"Body1") && names.contains(&"Body1 (1)"), "{names:?}");
    let piece =
        state.bodies.iter().find(|b| solidcraft_kernel::measure(&b.body).is_ok_and(|m| m.bbox.min.x > 54.0)).unwrap_or_else(|| panic!("{names:?}"));
    // The piece: the disc beyond the chord 15 from its centre, 30 high and two 5 mm pads on it.
    let beyond = a - segment(15.0);
    let v = solidcraft_kernel::measure(&piece.body).unwrap().volume;
    assert!((v - 40.0 * beyond).abs() < 40.0 * beyond * 1e-6, "{v} vs {}", 40.0 * beyond);
    let planes: Vec<f64> = sketches.iter().map(|id| state.sketch(*id).unwrap().plane.origin.z).collect();
    assert!((planes[0] - 20.0).abs() < 1e-9 && (planes[1] + 10.0).abs() < 1e-9, "{planes:?}");
    // The slab less the cut's x 40…50, 90000, and the piece: nothing else of the cylinder is left,
    // as it only begins at x = 40, so all of it short of x = 55 is cut away.
    let want = 90_000.0 + 40.0 * beyond;
    assert!((total(&s) - want).abs() < want * 1e-6, "{} vs {want}", total(&s));
    // Back to 20: the piece is part of the slab's body again, and so are the caps.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((total(&s) - joined).abs() < joined * 1e-6, "{} vs {joined}", total(&s));
}

#[test]
fn a_face_extrude_whose_face_outline_cant_be_read_again_fails_instead_of_keeping_the_old_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Base"}));
    let pad =
        run(&mut s, "solid.extrude", json!({"face": [5, 5, 20], "distance": 10, "operation": "join", "name": "Pad"}))["feature"].as_u64().unwrap();
    let FeatureKind::Extrude { sketch, .. } = s.doc.feature(pad).unwrap().kind else { panic!("extrude") };
    let sketch = sketch.0;
    check(&mut s, 1200.0 * 30.0, false, 30.0);
    // The face's outline no longer reads as the attached face's (its link names another face):
    // the sketch can't say where the face's edges are now.
    let link = s.doc.sketch(sketch).unwrap().links.iter().position(|link| link.auto_face).unwrap();
    s.doc_mut().sketch_mut(sketch).unwrap().links[link].face_name = Some("F9:start".into());
    s.refresh();
    let result = |id: u64| s.model.results.iter().find(|r| r.id == id).unwrap().clone();
    let failed = result(sketch).error.unwrap_or_else(|| panic!("the sketch keeps its last outline: {:?}", result(sketch)));
    assert!(failed.contains("is lost"), "{failed}");
    assert!(result(pad).error.is_some(), "the pad is built from the stale outline");
    // Only Base is left: 40 x 30 x 20.
    let got: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!((got - 24_000.0).abs() < 1e-6, "{got}");
}

#[test]
fn a_face_extrude_keeps_its_face_when_a_cut_put_before_it_only_touches_the_face() {
    // #6065: a cut put earlier in the timeline whose tool only touches the top face (drawn on it,
    // extruded away from the body) removes nothing, yet leaves the top face no longer told apart
    // from the tool's cap on its plane. The face is unchanged, so the pad on it is still built.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "new", "name": "Base"}));
    let pad =
        run(&mut s, "solid.extrude", json!({"face": [5, 5, 20], "distance": 10, "operation": "join", "name": "Pad"}))["feature"].as_u64().unwrap();
    let FeatureKind::Extrude { sketch, .. } = s.doc.feature(pad).unwrap().kind else { panic!("extrude") };
    let sketch = sketch.0;
    run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 20]}, "name": "Tool"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tool", "distance": 10, "operation": "cut", "name": "Air cut"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    s.refresh();
    let result = |id: u64| s.model.results.iter().find(|r| r.id == id).unwrap().clone();
    assert!(result(sketch).error.is_none(), "{:?}", result(sketch));
    assert!(result(pad).error.is_none(), "{:?}", result(pad));
    // Base and the pad on its whole top: 40 x 30 x (20 + 10).
    let got: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!((got - 36_000.0).abs() < 1e-6, "{got}");
}

#[test]
fn a_face_extrude_is_lost_when_a_cut_put_before_it_only_touches_the_face_and_the_face_changes_radius() {
    // Found again at its saved point, a face must be the face the sketch holds. A disc's radius is
    // kept on its circle, not on a point (the centre stays): the same edges it is not.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "new", "name": "Base"}));
    let pad =
        run(&mut s, "solid.extrude", json!({"face": [0, 0, 20], "distance": 10, "operation": "join", "name": "Pad"}))["feature"].as_u64().unwrap();
    let FeatureKind::Extrude { sketch, .. } = s.doc.feature(pad).unwrap().kind else { panic!("extrude") };
    let sketch = sketch.0;
    run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}, "name": "Tool"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tool", "distance": 10, "operation": "cut", "name": "Air cut"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    s.refresh();
    let result = |s: &Session, id: u64| s.model.results.iter().find(|r| r.id == id).unwrap().clone();
    let total = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    // The face is as it was: the disc 10 round, 20 and 10 tall.
    assert!(result(&s, sketch).error.is_none(), "{:?}", result(&s, sketch).error);
    assert!(result(&s, pad).error.is_none(), "{:?}", result(&s, pad).error);
    let want = 30.0 * PI * 100.0;
    assert!((total(&s) - want).abs() < want * 1e-6, "{} vs {want}", total(&s));
    // 12 round: the circle's centre has not moved, its radius has. The face is not the same one.
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "12 mm"}));
    s.refresh();
    let sketch_result = result(&s, sketch);
    let failed = sketch_result.error.unwrap_or_else(|| panic!("a face of another radius was taken for unchanged: {:?}", sketch_result.warning));
    assert!(failed.contains("is lost"), "{failed}");
}

/// The body's scx record: equal for bodies of the same topology and geometry.
fn record(body: &solidcraft_kernel::Body) -> Vec<u8> {
    solidcraft_kernel::scx_record_text(body).unwrap().into_bytes()
}

/// A face the kernel stopped on before it decided whether it is flat has no plane normal: only a
/// blend or a revolution goes undecided, and its display mesh's first triangle would give a
/// curved one a normal, so Align and the other face commands refuse it. A plane and a curved
/// face keep their answers.
#[test]
fn an_undecided_face_has_no_plane_normal() {
    use solidcraft_kernel::SketchPlane;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [60, 0, 0], "operation": "new_body", "body_name": "Rod"}));
    let st = s.model.state();
    let plate = &st.body("Plate").unwrap().body;
    let top = (0..plate.face_count())
        .find(|&f| matches!(plate.sketch_plane_of_face(f), SketchPlane::Flat(p) if p.normal().z > 0.5 && p.origin.z > 4.0))
        .expect("the plate's top face");
    let n = super::flat_normal(plate.sketch_plane_of_face(top)).expect("a plane's normal");
    assert!((n.z - 1.0).abs() < 1e-12, "{n:?}");
    let rod = &st.body("Rod").unwrap().body;
    let side = (0..rod.face_count()).find(|&f| rod.sketch_plane_of_face(f) == SketchPlane::NotFlat).expect("the rod's side");
    assert_eq!(super::flat_normal(rod.sketch_plane_of_face(side)), None);
    assert_eq!(super::flat_normal(SketchPlane::Undecided), None);
}

/// A face extrude cut on a pad's top face. Widening the slot `w` past the pad splits a 1 x 30
/// strip off the face, and both pieces keep the face's name (decision 94): an extrude made on the
/// whole face takes every piece (840 + 30 mm2, 0.5 deep: 9770 - 435 = 9335), and goes back to the
/// one face (9340) when the slot narrows again; so does the same saved design opened again, and
/// undone and redone. One made at the new width on the large piece (a pick confined to it, whether
/// or not it lies nearer the strip's centre) takes that piece alone (840 mm2: 9350).
///
/// Test change (D94): after the widening this read 9350, the extrude following the picked piece
/// alone (840 mm2 at 0.5 deep), a value main pinned on purpose (373d922fa8). Brett's ruling
/// (decision 94) overturns it: the extrude was made on the whole face, so it takes every piece,
/// 840 + 30 mm2 at 0.5 deep: 9770 - 435 = 9335.
#[test]
fn a_face_extrude_follows_every_piece_of_the_face_it_was_made_on() {
    let volume = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    let build = |w: &str, pick: [f64; 3]| {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "w", "expression": w}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, 0], "body_name": "B"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 30, "width": 30, "height": 2, "center": [0, 0, 6], "operation": "join", "targets": ["B"], "name": "pad"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": 1, "width": "w", "height": 1, "center": [13.5, 0, 6.5], "operation": "cut", "targets": ["B"], "name": "slot"}),
        );
        run(
            &mut s,
            "solid.extrude",
            json!({"faces": [pick], "face_body": "B", "operation": "cut", "direction": "negative", "distance": "0.5 mm", "targets": ["B"], "name": "C"}),
        );
        s
    };
    let clean = |s: &mut Session| {
        s.refresh();
        let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect();
        assert!(notes.is_empty(), "{notes:?}");
    };
    for pick in [[0., 0., 7.], [12., 10., 7.]] {
        let mut s = build("20 mm", pick);
        // 40 x 40 x 5 + 30 x 30 x 2, less the slot (1 x 20 x 1) and the face (900 - 20) 0.5 deep.
        assert!((volume(&s) - 9340.).abs() < 1e-6, "{pick:?}: {}", volume(&s));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "34 mm"}));
        clean(&mut s);
        // The slot (1 x 30 x 1) runs through the pad; both pieces (28 x 30 and 1 x 30) cut 0.5 deep.
        assert!((volume(&s) - 9335.).abs() < 1e-6, "{pick:?}: {}", volume(&s));
        // The same saved reference, opened again and evaluated from nothing.
        let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
        clean(&mut reopened);
        assert!((volume(&reopened) - 9335.).abs() < 1e-6, "{pick:?} reopened: {}", volume(&reopened));
        let mut fresh = build("34 mm", pick);
        clean(&mut fresh);
        assert!((volume(&fresh) - 9350.).abs() < 1e-6, "{pick:?}: {}", volume(&fresh));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
        clean(&mut s);
        assert!((volume(&s) - 9340.).abs() < 1e-6, "{pick:?}: {}", volume(&s));
        run(&mut s, "edit.undo", json!({}));
        clean(&mut s);
        assert!((volume(&s) - 9335.).abs() < 1e-6, "{pick:?} undone: {}", volume(&s));
        run(&mut s, "edit.redo", json!({}));
        clean(&mut s);
        assert!((volume(&s) - 9340.).abs() < 1e-6, "{pick:?} redone: {}", volume(&s));
    }
}

/// A face extrude cut on a pad's top face with a hole in it. Growing the pad `s` from 20 to 30
/// brings its side onto a trim that cuts it back, so the face's edge there has another name, and
/// the hole is a smaller share of the face: the outline can no longer be matched to the link's,
/// though the face is still the one face its anchor finds. Nothing in the extrude's sketch holds
/// the link's curves, so the extrude follows the face as it is now, as one built at 30 does.
#[test]
fn a_face_extrude_follows_its_face_when_the_outline_cannot_be_matched() {
    let volume = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    let build = |size: &str| {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "s", "expression": size}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, 0], "body_name": "B"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": "s", "width": "s", "height": 2, "center": [0, 0, 6], "operation": "join", "targets": ["B"], "name": "pad"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 5, "height": 2, "base": [0, 0, 5], "axis": "Z", "operation": "cut", "targets": ["B"], "name": "hole"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": 13, "width": 50, "height": 3, "corner": [12, -25, 4.5], "operation": "cut", "targets": ["B"], "name": "trim"}),
        );
        run(
            &mut s,
            "solid.extrude",
            json!({"faces": [[-7, 0, 7]], "face_body": "B", "operation": "cut", "direction": "negative", "distance": "0.5 mm", "targets": ["B"], "name": "C"}),
        );
        s
    };
    let clean = |s: &mut Session| {
        s.refresh();
        let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect();
        assert!(notes.is_empty(), "{notes:?}");
    };
    // The base less the trim's 8 x 40 x 0.5 notch, the pad less the hole (r 5, 2 deep), less the
    // pad's top face (less the hole's 25 pi) cut 0.5 deep: at 20 the pad is 20 x 20, at 30 the
    // trim leaves 27 x 30 of it.
    let at = |side: f64, width: f64| 8000. - 160. + side * width * 2. - 50. * PI - 0.5 * (side * width - 25. * PI);
    let mut s = build("20 mm");
    assert!((volume(&s) - at(20., 20.)).abs() < 1e-6, "{}", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "s", "expression": "30 mm"}));
    clean(&mut s);
    assert!((volume(&s) - at(27., 30.)).abs() < 1e-6, "{}", volume(&s));
    let mut fresh = build("30 mm");
    clean(&mut fresh);
    assert!((volume(&fresh) - at(27., 30.)).abs() < 1e-6, "{}", volume(&fresh));
    run(&mut s, "parameters.change", json!({"name": "s", "expression": "20 mm"}));
    clean(&mut s);
    assert!((volume(&s) - at(20., 20.)).abs() < 1e-6, "{}", volume(&s));
}

/// [`a_face_extrude_follows_its_face_when_the_outline_cannot_be_matched`]'s part at pad size
/// `size`, with the id of the face extrude's sketch.
fn trimmed_pad(size: &str) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "s", "expression": size}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, 0], "body_name": "B"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "s", "width": "s", "height": 2, "center": [0, 0, 6], "operation": "join", "targets": ["B"], "name": "pad"}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": 2, "base": [0, 0, 5], "axis": "Z", "operation": "cut", "targets": ["B"], "name": "hole"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 13, "width": 50, "height": 3, "corner": [12, -25, 4.5], "operation": "cut", "targets": ["B"], "name": "trim"}),
    );
    run(
        &mut s,
        "solid.extrude",
        json!({"faces": [[-7, 0, 7]], "face_body": "B", "operation": "cut", "direction": "negative", "distance": "0.5 mm", "targets": ["B"], "name": "C"}),
    );
    let sketch = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).unwrap().id;
    (s, sketch)
}

/// The ids of the points and curves of `sketch`'s projection as the evaluated model has them.
fn projected_ids(s: &Session, sketch: u64) -> (Vec<String>, Vec<String>) {
    let st = s.model.state();
    let sk = &st.sketch(sketch).unwrap().sketch;
    (
        sk.points.iter().filter(|p| p.link.is_some()).map(|p| p.id.clone()).collect(),
        sk.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect(),
    )
}

/// Whether a face extrude's sketch may make its projection again depends on the features after
/// it: one that projects a curve of it names that curve. Its result then follows, warm or cold.
#[test]
fn a_face_extrude_sketch_whose_curve_a_later_sketch_projects_is_evaluated_alike_warm_and_cold() {
    let (mut s, sketch) = trimmed_pad("20 mm");
    run(&mut s, "parameters.change", json!({"name": "s", "expression": "30 mm"}));
    s.refresh();
    let (_, curves) = projected_ids(&s, sketch);
    let name = s.doc.feature(sketch).unwrap().name.clone();
    run(&mut s, "sketch.create", json!({"plane": "XY", "project_edges": false}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": name, "curve": curves[0]}]}));
    run(&mut s, "sketch.finish", json!({}));
    s.refresh();
    let mut cold = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    cold.refresh();
    let warning = |s: &Session| s.model.result(sketch).and_then(|r| r.warning.clone());
    let volume = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
    assert_eq!(warning(&s), warning(&cold));
    assert!((volume(&s) - volume(&cold)).abs() < 1e-6, "{} vs {}", volume(&s), volume(&cold));
}

/// Editing the sketch of [`a_face_extrude_follows_its_face_when_the_outline_cannot_be_matched`]
/// starts from its projection as evaluation made it again: a command names its new points, and
/// Finish keeps them.
#[test]
fn editing_a_face_extrude_sketch_starts_from_the_projection_evaluation_made_again() {
    let (mut s, sketch) = trimmed_pad("20 mm");
    run(&mut s, "parameters.change", json!({"name": "s", "expression": "30 mm"}));
    s.refresh();
    let (points, curves) = projected_ids(&s, sketch);
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.line", json!({"points": [points[0], [-30, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    s.refresh();
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(projected_ids(&s, sketch).1, curves);
    let stored = match &s.doc.feature(sketch).unwrap().kind {
        FeatureKind::Sketch { sketch, .. } => sketch.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect::<Vec<_>>(),
        _ => panic!("not a sketch"),
    };
    assert_eq!(stored, curves);
}

/// [`a_face_extrude_follows_the_picked_piece_when_a_slot_splits_its_face`]'s part with a later
/// sketch that projects a curve of the face extrude's sketch. That curve is named outside the
/// sketch, so when the slot splits the face the link is not read again from the picked piece,
/// which could change its curves: it keeps its last outline, and the extrude says so.
#[test]
fn a_face_extrude_sketch_whose_curve_a_later_sketch_projects_keeps_its_outline_when_its_face_splits() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, 0], "body_name": "B"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 30, "width": 30, "height": 2, "center": [0, 0, 6], "operation": "join", "targets": ["B"], "name": "pad"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 1, "width": "w", "height": 1, "center": [13.5, 0, 6.5], "operation": "cut", "targets": ["B"], "name": "slot"}),
    );
    run(
        &mut s,
        "solid.extrude",
        json!({"faces": [[0, 0, 7]], "face_body": "B", "operation": "cut", "direction": "negative", "distance": "0.5 mm", "targets": ["B"], "name": "C"}),
    );
    let sketch = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).unwrap().id;
    let (_, curves) = projected_ids(&s, sketch);
    let name = s.doc.feature(sketch).unwrap().name.clone();
    run(&mut s, "sketch.create", json!({"plane": "XY", "project_edges": false}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": name, "curve": curves[0]}]}));
    run(&mut s, "sketch.finish", json!({}));
    s.refresh();
    let notes: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect();
    assert!(notes.is_empty(), "{notes:?}");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "34 mm"}));
    s.refresh();
    assert!(s.model.state().sketch(sketch).unwrap().sketch.links.iter().any(|l| l.lost), "the sketch keeps its last outline");
    let cut = s.doc.find_feature("C").unwrap().id;
    let result = s.model.result(cut).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.warning.as_deref().is_some_and(|w| w.contains("last outline")), "{:?}", result.warning);
}

use solidcraft_values::Vec3 as Pt;

thread_local! {
    /// The bodies `face_at_state` read the triangles of on this thread.
    static BODY_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one body whose triangles `face_at_state` reads.
pub(super) fn count_body_scan() {
    BODY_SCANS.with(|c| c.set(c.get() + 1));
}

type PickKey = Result<Option<(u32, String)>, Vec<String>>;

/// `face_at_state` as it was, on the display mesh: every kept body's triangles are read. Only the
/// face and body it picks are compared, on bodies whose faces the mesh holds exactly (boxes) or
/// at a sphere's pole, where a mesh vertex lies on the sphere: its distances were the mesh's.
fn face_at_on_mesh(st: &solidcraft_doc::ModelState, p: Pt, only: Option<&str>) -> PickKey {
    let mut best: Option<(u32, f64, String)> = None;
    let mut tied: Vec<String> = Vec::new();
    for b in st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)) {
        let m = b.mesh();
        let mut near: Option<(u32, f64)> = None;
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([a, bb, c]) = m.tri(t) else { continue };
            let d = crate::cmd::mesh::point_triangle_dist(p, a, bb, c);
            if near.is_none_or(|(_, nd)| d < nd) {
                near = Some((*f, d));
            }
        }
        if let Some((f, d)) = near {
            if best.as_ref().is_none_or(|x| d < x.1 - 1e-8) {
                best = Some((f, d, b.name.clone()));
                tied.clear();
            } else if best.as_ref().is_some_and(|x| (d - x.1).abs() <= 1e-8) {
                tied.push(b.name.clone());
            }
        }
    }
    match best {
        Some(b) if !tied.is_empty() => Err(std::iter::once(b.2).chain(tied).collect()),
        b => Ok(b.map(|(f, _, n)| (f, n))),
    }
}

/// Asserts `face_at_state` picks the face and body the mesh picked (or names the same bodies for a
/// shared pick), at the exact distance `want` (worked out by hand; ignored for a shared pick);
/// returns the bodies it measured and the bodies kept.
fn same_pick(st: &solidcraft_doc::ModelState, p: Pt, only: Option<&str>, want: f64) -> (usize, usize) {
    BODY_SCANS.with(|c| c.set(0));
    let hit = super::face_at_state(st, p, only);
    let read = BODY_SCANS.with(std::cell::Cell::get);
    if let Ok(Some(h)) = &hit {
        assert!((h.distance - want).abs() <= 1e-9, "{p:?}: {} from the face, not {want}", h.distance);
    }
    let now: PickKey = hit.map(|o| o.map(|h| (h.face, h.body)));
    assert_eq!(now, face_at_on_mesh(st, p, only), "{p:?} only {only:?}");
    (read, st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)).count())
}

/// A body far from the pick is not measured: a block (40 × 30 × 20 from the origin) and 30 spheres
/// of radius 2 centred at (100 + 10i, 15, 10). One pick on the block, in the air, on a sphere,
/// at 1e7 and NaN.
#[test]
fn a_face_pick_reads_only_the_bodies_its_box_can_reach() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Block"}));
    for i in 0..30 {
        let (centre, name) = ([100.0 + 10.0 * f64::from(i), 15.0, 10.0], format!("S{i}"));
        run(&mut s, "solid.sphere", json!({"radius": 2, "center": centre, "operation": "new", "body_name": name}));
    }
    let st = s.model.state();
    // On the block's top (z = 20): 0 away.
    assert_eq!(same_pick(&st, Pt::new(20.0, 15.0, 20.0), None, 0.0), (1, 31), "on the block");
    // 40 above the top; the nearest sphere, S0, is √(80² + 50²) − 2 ≈ 92.3 away.
    assert_eq!(same_pick(&st, Pt::new(20.0, 15.0, 60.0), None, 40.0), (1, 31), "in the air");
    // S0's top pole, (100, 15, 12): 0 away.
    let (read, _) = same_pick(&st, Pt::new(100.0, 15.0, 12.0), None, 0.0);
    assert!(read <= 3, "on a sphere: {read} bodies read");
    // S7 alone, centred at (170, 15, 10): √(150² + 10²) − 2 from (20, 15, 20).
    assert_eq!(same_pick(&st, Pt::new(20.0, 15.0, 20.0), Some("S7"), (150.0_f64 * 150.0 + 100.0).sqrt() - 2.0).0, 1, "`only` keeps one body");
    // A point a million block sizes off is on no face (the mesh named the block's, which every
    // caller then refused as too far); a point that is not finite is on none either.
    for p in [Pt::new(1e7, 0.0, 0.0), Pt::new(f64::NAN, 0.0, 0.0), Pt::new(f64::INFINITY, 0.0, 0.0)] {
        assert!(super::face_at_state(&st, p, None).is_ok_and(|h| h.is_none_or(|h| !h.near())), "{p:?}");
    }
}

/// Bodies touching flush stay ambiguous with the same names in the same order (document order
/// decides), and a moved component is boxed where it is placed.
#[test]
fn a_face_pick_on_flush_or_moved_bodies_answers_as_before() {
    let mut s = Session::default();
    flush_boxes(&mut s);
    let st = s.model.state();
    assert_eq!(same_pick(&st, Pt::new(15.0, 0.0, 7.5), None, 0.0), (2, 2));
    assert_eq!(super::face_at_state(&st, Pt::new(15.0, 0.0, 7.5), None).err(), Some(vec!["Big".to_string(), "Small".to_string()]));
    same_pick(&st, Pt::new(15.0, 0.0, 7.5), Some("Small"), 0.0);
    // Small first: the error names them the other way round.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [10, -10, 5], "operation": "new", "body_name": "Small"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Big"}));
    let st = s.model.state();
    same_pick(&st, Pt::new(15.0, 0.0, 7.5), None, 0.0);
    assert_eq!(super::face_at_state(&st, Pt::new(15.0, 0.0, 7.5), None).err(), Some(vec!["Small".to_string(), "Big".to_string()]));
    // A component moved 40 mm along X: its body is read where it is shown.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Reference", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Base", "body_name": "Stock"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 30], "name": "Cube", "body_name": "Moved"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [40, 0, 0], "capture": true}));
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 2);
    // Stock is [0, 20]³; Moved is [40, 50] × [0, 10] × [30, 40]. (5, 5, 40) is 20 above Stock's
    // top and 35 from Moved's side.
    for (p, want) in [(Pt::new(10.0, 10.0, 20.0), 0.0), (Pt::new(45.0, 5.0, 40.0), 0.0), (Pt::new(5.0, 5.0, 40.0), 20.0)] {
        same_pick(&world, p, None, want);
    }
    // On the body first in the model, the other, 40 mm off, is not read.
    let on_first = if world.bodies[0].name == "Stock" { Pt::new(10.0, 10.0, 20.0) } else { Pt::new(45.0, 5.0, 40.0) };
    assert_eq!(same_pick(&world, on_first, None, 0.0), (1, 2), "the placed box is far");
    same_pick(&world, Pt::new(45.0, 5.0, 40.0), Some(world.bodies[1].name.as_str()), 0.0);
}

/// A pick where two round walls touch on a line, gears in mesh, is on both: the exact distance to
/// each wall is 0 there, where the display meshes, whose chords cut inside each circle, put it
/// nearer one. Discs of radius 10 at the origin and 20 at (30, 0) touch at (10, 0).
#[test]
fn a_face_pick_where_round_walls_touch_names_both_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 5, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 5, "operation": "new", "body_name": "B"}));
    let st = s.model.state();
    assert_eq!(super::face_at_state(&st, Pt::new(10.0, 0.0, 2.5), None).err(), Some(vec!["A".to_string(), "B".to_string()]));
    // Off the line, 1 mm into the gap above it: √(10² + 1²) − 10 ≈ 0.0499 from A and
    // √(20² + 1²) − 20 ≈ 0.0250 from B, so B's wall, the flatter, is the nearer.
    let hit = super::face_at_state(&st, Pt::new(10.0, 1.0, 2.5), None).unwrap().unwrap();
    assert_eq!(hit.body, "B");
    assert!((hit.distance - (401.0_f64.sqrt() - 20.0)).abs() <= 1e-9, "{}", hit.distance);
}

/// Each face's normal and planarity come from the exact face: a box's top is the plane z = 20 with
/// normal +Z, a cylinder's wall is not planar and has no normal, and a point 1 mm off the top is
/// still on it (a thousandth of the box's diagonal √(40² + 30² + 20²) ≈ 53.9, ten times over,
/// is 0.539 mm: 1 mm is not).
#[test]
fn face_normals_and_planarity_are_read_on_the_exact_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "new", "body_name": "Rod"}));
    let n = super::face_normal_in(&s, Pt::new(20.0, 15.0, 20.0), None).unwrap();
    assert!((n - Pt::new(0.0, 0.0, 1.0)).len() < 1e-12, "{n:?}");
    assert_eq!(super::face_is_planar(&s, Pt::new(20.0, 15.0, 20.0), None), Some(true));
    assert_eq!(super::face_is_planar(&s, Pt::new(105.0, 0.0, 5.0), None), Some(false));
    assert_eq!(super::face_normal_in(&s, Pt::new(105.0, 0.0, 5.0), None), None);
    assert_eq!(super::face_is_planar(&s, Pt::new(20.0, 15.0, 20.5), None), Some(true), "0.5 mm off");
    assert_eq!(super::face_is_planar(&s, Pt::new(20.0, 15.0, 21.0), None), None, "1 mm off");
    // No mesh-body facet on a B-rep body.
    assert_eq!(super::mesh_facet(&s.model.state(), Pt::new(20.0, 15.0, 20.0)), None);
}

/// Refs #9511: a tangent cylindrical face on another body must not steal this planar pick.
#[test]
fn offset_face_beside_a_tangent_round_body_uses_the_reported_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":60,"width":60,"height":40,"corner":[-30,-30,-20],"body_name":"Body1"}));
    for x in [-30, 30] {
        run(&mut s, "solid.cylinder", json!({"radius":20,"height":60,"base":[x,-30,0],"axis":"Y","operation":"join","targets":["Body1"]}));
    }
    run(&mut s, "solid.box", json!({"length":100,"width":60,"height":40,"corner":[-50,-30,-20],"body_name":"Body3"}));
    run(&mut s, "solid.offset_face", json!({"distance":"15 mm","faces":[[-49.99999999994657,-1.3957455442087507,9.267469101761492]]}));
    let measurement = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measurement["body_count"], 2);
    for (name, expected) in [("Body1", (60.0 * 40.0 + PI * 400.0) * 60.0), ("Body3", 115.0 * 60.0 * 40.0)] {
        let body = measurement["bodies"].as_array().unwrap().iter().find(|body| body["name"] == name).unwrap();
        assert_eq!(body["closed"], true);
        assert!((body["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6);
        assert!(s.model.state().body(name).unwrap().body.validity().is_empty());
    }
}

#[test]
fn qualified_round_wall_edge_reopens_when_the_wall_is_whole() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":10,"body_name":"Pin"}));
    s.refresh();
    // The old wall piece was bounded by a blend that is absent from the rebuilt
    // whole cylinder. F1:top still bounds it and would give an exact piece match.
    let saved = "F1:bottom|F1:side#[F2:blend(F1:side|F1:top)]";
    let state = s.model.state();
    let body = &state.bodies[0];
    let original = solidcraft_doc::naming::locate_edge(body, "F1:bottom|F1:side", Vec3::new(5., 0., 0.)).unwrap();
    let recovered = solidcraft_doc::naming::locate_edge(body, saved, Vec3::new(5., 0., 0.)).unwrap();
    assert_eq!(original.edge, recovered.edge);
    // A surviving qualifier still identifies the edge even when the pick moved.
    let supported = solidcraft_doc::naming::locate_edge(body, "F1:bottom|F1:side#[F1:top]", Vec3::new(5., 0., 5.)).unwrap();
    assert_eq!(original.edge, supported.edge);
    assert!(!supported.on_point);
    // The bottom qualifier survives while the blend does not: context must take
    // priority over whole-round recovery. The bottom rim is at z = 0, so the
    // saved pick at z = 5 is off that edge on this radius-5, height-10 cylinder.
    let partial = "F1:bottom|F1:side#[F1:bottom,F2:blend(F1:side|F1:top)]";
    let supported = solidcraft_doc::naming::locate_edge(body, partial, Vec3::new(5., 0., 5.)).unwrap();
    assert_eq!(original.edge, supported.edge);
    assert!(!supported.on_point);
    // With the qualifying blend gone, the saved point must lie on the exact curve.
    assert!(solidcraft_doc::naming::locate_edge(body, saved, Vec3::new(5., 0., 5.)).is_err());
    assert!(solidcraft_doc::naming::locate_edge(body, "F1:bottom|F1:side#[F2:blend(F1:side|F1:top)]@F9.1", Vec3::new(5., 0., 0.)).is_err());
    run(&mut s, "solid.chamfer", json!({"edges":[[5,0,0]],"distance":1}));
    let mut stored: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    stored["features"][1]["edge_names"][0] = json!(saved);
    let mut reopened = Session::new(Document::from_json(&stored.to_string()).unwrap());
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    let state = reopened.model.state();
    let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
    // Cylinder: pi*5^2*10. A 1 mm bottom chamfer removes the rotated
    // triangle: integral_0^1 pi*(25 - (4+z)^2) dz = 14*pi/3.
    let expected = (250. - 14. / 3.) * PI;
    assert!((volume - expected).abs() < 1e-6, "{volume} vs {expected}");
}

/// #9267: the wall of a patterned hole was split after it was copied, so its saved name has the copy
/// before the piece (`F2:side@F3.1#[...]`). It finds the whole wall of that copy, and no other.
#[test]
fn a_patterned_holes_edge_saved_on_a_piece_of_its_wall_is_found_when_the_wall_is_whole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -10, 0], "length": 60, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [-15, 0, 0], "radius": 5, "height": 10, "operation": "cut", "name": "Hole"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    // The rim of the copy at x = 15, away from where its circle starts and ends.
    let rim = Vec3::new(15., 5., 0.);
    run(&mut s, "solid.chamfer", json!({"edges": [[15, 5, 0]], "distance": 1}));
    let stored: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let whole = stored["features"][3]["edge_names"][0].as_str().unwrap().to_string();
    let wall = whole.split('|').find(|f| f.contains('@')).unwrap().to_string();
    let saved = whole.replace(&wall, &format!("{wall}#[F9:blend(F2:side|F1:top)]"));

    run(&mut s, "edit.undo", json!({}));
    s.refresh();
    let state = s.model.state();
    let body = &state.bodies[0];
    let locate = |name: &str, at: Vec3| solidcraft_doc::naming::locate_edge(body, name, at);
    assert_eq!(locate(&saved, rim).unwrap().edge, locate(&whole, rim).unwrap().edge);
    // Off that rim, on the other hole's rim, or for a copy there isn't: lost, as before.
    assert!(locate(&saved, Vec3::new(15., 5., 5.)).is_err());
    assert!(locate(&saved, Vec3::new(-15., 5., 0.)).is_err());
    let (hole, _) = wall.rsplit_once('.').unwrap();
    assert!(locate(&saved.replace(&wall, &format!("{hole}.7")), rim).is_err());
}

/// Refs #10422: cutting down from a filleted cylinder cap must preserve the round rim.
#[test]
fn a_negative_face_extrude_cuts_a_filleted_cylinder_cap() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":10,"body_name":"Body1"}));
    run(&mut s, "solid.fillet", json!({"edges":[[10,0,10]],"radius":2}));
    run(&mut s, "solid.extrude", json!({"face":[0,0,10],"face_body":"Body1","distance":-9,"operation":"cut"}));
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["closed"], true);
    // Start with pi*10^2*10, remove the radius-8 cap down 9 mm, and the
    // outer top corner rounded at R2. Revolving the removed corner about Z
    // gives 2*pi*integral_0^2 (8+x)*(2-sqrt(4-x^2)) dx
    // = 2*pi*(8*(4-pi)+4/3).
    let expected = 1000.0 * PI - 64.0 * PI * 9.0 - 2.0 * PI * (8.0 * (4.0 - PI) + 4.0 / 3.0);
    let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - expected).abs() < 1e-5, "{volume} vs {expected}");
}

/// Refs #2939: clearance on a partial spherical pocket must accept both face-edit commands.
#[test]
fn spherical_pocket_offset_and_press_pull_preserve_clearance_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 20}));
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 20], "radius": 10, "operation": "cut"}));
    for (command, params, radius) in [
        ("solid.offset_face", json!({"faces": [[0, 0, 10]], "distance": -0.5}), 10.5_f64),
        ("solid.press_pull", json!({"face": [0, 0, 9.5], "distance": 0.5}), 10.0_f64),
    ] {
        run(&mut s, command, params);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1);
        assert_eq!(m["bodies"][0]["closed"], true);
        // The sphere's centre is on the box's top; its lower hemisphere is the pocket.
        let want = 30.0 * 30.0 * 20.0 - 2.0 * PI * solidcraft_math::det::powi(radius, 3) / 3.0;
        let got = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-3, "{command}: {got} vs {want}");
    }
}

/// A face used as a profile is the face, holes and all, whether picked as `face` or in `faces`:
/// the point the profile is chosen by lies inside the face's exact trims (the kernel's), however
/// near its hole the pick was. A 20 × 20 × 10 block with a through hole of radius 5 at its centre
/// has 4000 − 250π; its top extruded 5 up adds the ring, (400 − 25π) × 5, giving 6000 − 375π.
#[test]
fn a_face_with_a_hole_extrudes_as_a_ring_picked_beside_the_hole() {
    for key in ["face", "faces"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "operation": "new", "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"base": [10, 10, 0], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "cut"}));
        // 0.5 off the hole's rim, on the top.
        let pick = json!([15.5, 10, 10]);
        let face = if key == "face" { pick } else { json!([pick]) };
        let mut params = json!({"distance": 5, "operation": "join"});
        params[key] = face;
        run(&mut s, "solid.extrude", params);
        let want = 6000.0 - 375.0 * PI;
        let got = body_volume(&mut s, "Block");
        assert!((got - want).abs() < 1e-6, "{key}: {got} vs {want}");
    }
}

/// Decision 94: a face a cut splits across bodies stays attached to every piece. The part is a
/// 100 x 60 x 10 slab with a radius-20 boss 10 high on it; the slot `Slot` (4 wide, x = 6..10)
/// cuts it into Left (`Body1`, the larger) and Right (`Body1 (1)`). Every volume is worked out
/// from the shapes: the slot takes 4 x 60 x 10 of the slab and the boss's strip between x = 6 and
/// x = 10, of area `strip(6, 10)`.
mod split_face_attach {
    use crate::Session;
    use serde_json::Value;
    use solidcraft_derive::json;
    use std::f64::consts::PI;

    fn run(s: &mut Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    /// The area of the radius-20 circle about the origin between x = a and x = b.
    fn strip(a: f64, b: f64) -> f64 {
        let f = |x: f64| x * (400.0 - x * x).sqrt() + 400.0 * solidcraft_math::det::asin(x / 20.0);
        f(b) - f(a)
    }

    /// Slab and boss, before any slot: 60000 + 4000 pi.
    fn whole() -> f64 {
        60_000.0 + 4000.0 * PI
    }

    /// The part as the slot at x = 6..10 leaves it: Left and Right.
    fn left() -> f64 {
        // The slab west of x = 6, and the boss's part west of it.
        56.0 * 60.0 * 10.0 + 10.0 * strip(-20.0, 6.0)
    }
    fn right() -> f64 {
        40.0 * 60.0 * 10.0 + 10.0 * strip(10.0, 20.0)
    }

    fn part(sketch: &[([f64; 2], f64)]) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "center": [0, 0, 5], "name": "Slab"}));
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, 10], "operation": "join", "name": "Boss"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}, "name": "Top", "project_edges": false}));
        for (centre, radius) in sketch {
            run(&mut s, "sketch.circle.center", json!({"center": centre, "radius": radius}));
        }
        run(&mut s, "sketch.finish", json!({}));
        s
    }

    fn slot(s: &mut Session, from: f64, to: f64, name: &str) {
        let centre = (from + to) / 2.0;
        run(s, "solid.box", json!({"length": to - from, "width": 80, "height": 40, "center": [centre, 0, 10], "operation": "cut", "name": name}));
    }

    fn volume_of(s: &Session, name: &str) -> f64 {
        let st = s.model.state();
        let body = st.body(name).unwrap_or_else(|| panic!("no body `{name}` in {:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>()));
        solidcraft_kernel::measure(&body.body).unwrap().volume
    }

    fn names(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    fn notes(s: &Session) -> Vec<String> {
        s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).filter(|n| !n.contains("the cut split")).collect()
    }

    fn close(got: f64, want: f64) {
        assert!((got - want).abs() < want.abs() * 1e-7 + 1e-6, "{got} vs {want}");
    }

    /// The setup's volumes agree with the closed forms (the picture labels' 42,246.68 and 26,456.74).
    #[test]
    fn the_slot_splits_the_part_into_left_and_right() {
        let mut s = part(&[]);
        slot(&mut s, 6.0, 10.0, "Slot");
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        close(volume_of(&s, "Body1"), left());
        close(volume_of(&s, "Body1 (1)"), right());
        close(left() + right(), whole() - 2400.0 - 10.0 * strip(6.0, 10.0));
        let st = s.model.state();
        assert_eq!(st.body("Body1 (1)").unwrap().split_ancestry, ["Body1"]);
        assert!(st.body("Body1").unwrap().split_ancestry.is_empty());
    }

    /// Q1 = a: a circle r8 at x = 8 on the boss top, drawn before the slot, spans both pieces. Its
    /// Join takes the body the sketch is on as a whole: the post (512 pi) bridges Left and Right, and
    /// all three are one body, `Body1`.
    #[test]
    fn a_join_that_bridges_both_pieces_fuses_them() {
        let mut s = part(&[([8.0, 0.0], 8.0)]);
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 8, "operation": "join", "name": "Post"}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(names(&s), ["Body1"]);
        close(volume_of(&s, "Body1"), left() + right() + 512.0 * PI);
    }

    /// Two circles r3 that each sit on one piece are two tools: each joins the piece it stands on,
    /// and the pieces stay apart.
    #[test]
    fn disconnected_tools_join_the_piece_each_stands_on() {
        let mut s = part(&[([-10.0, 0.0], 3.0), ([15.0, 0.0], 3.0)]);
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 5, "operation": "join", "name": "Pins"}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        close(volume_of(&s, "Body1"), left() + 45.0 * PI);
        close(volume_of(&s, "Body1 (1)"), right() + 45.0 * PI);
    }

    /// Opposite rankings: a slab running far east makes Right the larger body (it keeps `Body1`)
    /// while Left holds the larger piece of the boss top. The bridge keeps the larger body's name,
    /// and the attachment's one body is the one with the larger piece.
    #[test]
    fn a_bridge_keeps_the_larger_bodys_name_not_the_larger_faces() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 160, "width": 60, "height": 10, "center": [50, 0, 5], "name": "Slab"}));
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, 10], "operation": "join", "name": "Boss"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}, "name": "Top", "project_edges": false}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 8}));
        run(&mut s, "sketch.finish", json!({}));
        slot(&mut s, 6.0, 10.0, "Slot");
        let east = 120.0 * 60.0 * 10.0 + 10.0 * strip(10.0, 20.0);
        let west = 36.0 * 60.0 * 10.0 + 10.0 * strip(-20.0, 6.0);
        close(volume_of(&s, "Body1"), east);
        close(volume_of(&s, "Body1 (1)"), west);
        let st = s.model.state();
        let doc = &s.doc;
        let anchor = doc
            .features
            .iter()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { plane, .. } if f.name == "Top" => {
                    solidcraft_doc::face_anchor::plane_face_anchor(plane).cloned()
                }
                _ => None,
            })
            .expect("the sketch's attachment");
        let largest = doc.anchored_largest_piece(&st, &anchor.target).expect("the largest piece");
        assert_eq!((largest.body.name.as_str(), largest.pieces), ("Body1 (1)", 2));
        assert_eq!(
            largest.warning("support face", "joint").as_deref(),
            Some("The support face split into 2 pieces. This joint uses the largest piece on Body1 (1).")
        );
        run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 8, "operation": "join", "name": "Post"}));
        s.refresh();
        assert_eq!(names(&s), ["Body1"]);
        close(volume_of(&s, "Body1"), east + west + 512.0 * PI);
    }

    /// A slot centred on the boss leaves two pieces of equal area: the tie goes to the first body by
    /// name, whatever order the kernel lists them in.
    #[test]
    fn an_equal_area_tie_takes_the_first_body_by_name() {
        let mut s = part(&[]);
        slot(&mut s, -2.0, 2.0, "Slot");
        let st = s.model.state();
        let anchor = s
            .doc
            .features
            .iter()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { plane, .. } => solidcraft_doc::face_anchor::plane_face_anchor(plane).cloned(),
                _ => None,
            })
            .unwrap();
        let pieces = s.doc.anchored_pieces(&st, &anchor.target).unwrap();
        assert_eq!(pieces.len(), 2);
        let area = |b: &solidcraft_doc::ModelBody, i: usize| b.body.face_centroid(i).unwrap().unwrap().0;
        let (a, b) = (area(pieces[0].0, pieces[0].1[0]), area(pieces[1].0, pieces[1].1[0]));
        close(a, strip(2.0, 20.0));
        close(b, strip(2.0, 20.0));
        let largest = s.doc.anchored_largest_piece(&st, &anchor.target).unwrap();
        assert_eq!(largest.body.name, "Body1");
    }

    /// Q2 = c: a cut that names `Body1` while the part is whole (the slot suppressed) stands for the
    /// whole body: once the slot splits it, the hole (r3, 5 deep: 45 pi) is cut in Right, where it
    /// lies. The same cut named once the part is in pieces means Left alone, and removes nothing.
    #[test]
    fn a_target_stored_before_the_split_follows_the_pieces_an_explicit_pick_does_not() {
        for before in [true, false] {
            let mut s = part(&[([15.0, 0.0], 3.0)]);
            slot(&mut s, 6.0, 10.0, "Slot");
            if before {
                run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
            }
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "Top", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Body1"], "name": "Pocket"}),
            );
            if before {
                run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
            }
            s.refresh();
            close(volume_of(&s, "Body1"), left());
            if before {
                assert_eq!(notes(&s), Vec::<String>::new());
                close(volume_of(&s, "Body1 (1)"), right() - 45.0 * PI);
            } else {
                assert!(notes(&s).iter().any(|n| n.contains("removes no material")), "{:?}", notes(&s));
                close(volume_of(&s, "Body1 (1)"), right());
            }
        }
    }

    /// A second slot (x = -10..-6) splits Left again: the whole target's pieces are found through
    /// both splits, by lineage, and both holes are cut.
    #[test]
    fn a_second_split_keeps_every_piece() {
        let mut s = part(&[([15.0, 0.0], 3.0), ([-15.0, 0.0], 3.0)]);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Top", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Body1"], "name": "Pocket"}),
        );
        // The slots go in before the pocket, as an edit earlier in the timeline would put them.
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        slot(&mut s, 6.0, 10.0, "Slot");
        slot(&mut s, -10.0, -6.0, "Slot2");
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(s.model.state().bodies.len(), 3);
        let total: f64 = names(&s).iter().map(|n| volume_of(&s, n)).sum();
        close(total, whole() - 4800.0 - 10.0 * strip(6.0, 10.0) - 10.0 * strip(-10.0, -6.0) - 90.0 * PI);
    }

    /// An intersect with the whole body (picked while whole) and a tool over Right alone: Right keeps
    /// the tool's 45 pi, Left (which the tool misses) goes, and nothing is refused.
    #[test]
    fn an_intersect_over_one_piece_keeps_that_piece() {
        let mut s = part(&[([15.0, 0.0], 3.0)]);
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Top", "distance": 5, "direction": "negative", "operation": "intersect", "targets": ["Body1"], "name": "Keep"}),
        );
        run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(names(&s), ["Body1 (1)"]);
        close(volume_of(&s, "Body1 (1)"), 45.0 * PI);
    }

    /// Q3 = b: a plane centred on the boss top needs one face. Made while the top was whole, with
    /// a slot then put in before it, it is centred on the largest piece, Left's (its centroid at
    /// x = -(2/3) 364^(3/2) / area), and its warning names that piece.
    #[test]
    fn a_centred_plane_takes_the_largest_piece_and_says_so() {
        let mut s = part(&[]);
        run(&mut s, "construct.plane.offset", json!({"base": {"face": [0, 0, 20]}, "offset": 0, "centred": true, "name": "TopPlane"}));
        run(&mut s, "timeline.rollback", json!({"position": 2}));
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        let id = s.doc.features.iter().find(|f| f.name == "TopPlane").unwrap().id;
        let warning = s.model.results.iter().find(|r| r.id == id).and_then(|r| r.warning.clone());
        assert_eq!(warning.as_deref(), Some("The face split into 2 pieces. This plane uses the largest piece on Body1."));
        let st = s.model.state();
        let anchor = s
            .doc
            .features
            .iter()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { plane, .. } => solidcraft_doc::face_anchor::plane_face_anchor(plane).cloned(),
                _ => None,
            })
            .unwrap();
        let largest = s.doc.anchored_largest_piece(&st, &anchor.target).unwrap();
        let centre = solidcraft_doc::face_anchor::face_centroid(largest.body, &[largest.index]).unwrap();
        let x = -(2.0 / 3.0) * (364f64 * 364f64.sqrt()) / strip(-20.0, 6.0);
        assert!((centre.x - x).abs() < 1e-6 && centre.y.abs() < 1e-6 && (centre.z - 20.0).abs() < 1e-9, "{centre:?} vs {x}");
    }

    /// The area of the disc of radius 8 about (8, 0) beyond a chord 2 from its centre: the part of
    /// the Q1 circle over each piece (x < 6 and x > 10).
    fn post_segment() -> f64 {
        64.0 * solidcraft_math::det::acos(0.25) - 2.0 * 60f64.sqrt()
    }

    /// Q2 = c for a Cut that bridges both pieces: the r8 circle at x = 8, cut 5 deep into a target
    /// `Body1` named while the part was whole, cuts both pieces (5 x the segment over each). The
    /// same cut naming `Body1` once the part is in pieces cuts Left alone; Right keeps its top.
    #[test]
    fn a_cut_named_while_whole_cuts_every_piece_it_meets() {
        for before in [true, false] {
            let mut s = part(&[([8.0, 0.0], 8.0)]);
            slot(&mut s, 6.0, 10.0, "Slot");
            if before {
                run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
            }
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "Top", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Body1"], "name": "Pocket"}),
            );
            if before {
                run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
            }
            s.refresh();
            assert_eq!(notes(&s), Vec::<String>::new());
            assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
            close(volume_of(&s, "Body1"), left() - 5.0 * post_segment());
            close(volume_of(&s, "Body1 (1)"), if before { right() - 5.0 * post_segment() } else { right() });
        }
    }

    /// A design saved before decision 94 has no `whole_targets`: each target is the body of that
    /// name alone, as before. Its bridging Join joins the post to the body the face was attached on
    /// (Left, today's q1 picture) and its cut stored before the split misses Right with the
    /// existing warning; reopened, it still builds the same.
    #[test]
    fn a_design_saved_before_decision_94_keeps_its_targets() {
        let mut s = part(&[([8.0, 0.0], 8.0), ([-15.0, 0.0], 3.0)]);
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 20]}, "name": "Pin", "project_edges": false}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 8, "operation": "join", "name": "Post"}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Pin", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Body1"], "name": "Pocket"}),
        );
        assert!(s.doc.features.iter().any(|f| !f.whole_targets.is_empty()));
        for f in &mut s.doc_mut().features {
            f.whole_targets.clear();
        }
        let bytes = solidcraft_io::write_design_container(&s.doc).unwrap();
        let mut s = Session::new(solidcraft_io::read_design(&bytes).unwrap());
        assert!(s.doc.features.iter().all(|f| f.whole_targets.is_empty()));
        let post = s.doc.features.iter().position(|f| f.name == "Post").unwrap();
        run(&mut s, "timeline.rollback", json!({"position": post}));
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        // The post (both circles' 8 mm: 512 pi + 72 pi) joins Left alone; the pocket misses.
        close(volume_of(&s, "Body1"), left() + 512.0 * PI + 72.0 * PI);
        close(volume_of(&s, "Body1 (1)"), right());
        assert!(notes(&s).iter().any(|n| n.contains("removes no material")), "{:?}", notes(&s));
    }

    /// A loft joined from the sketch on the boss top (the r8 circle at x = 8 up to the same circle
    /// 8 above) takes the sketch's body as a whole, as an extrude does: its 512 pi bridges Left and
    /// Right into one body.
    #[test]
    fn a_loft_that_bridges_both_pieces_fuses_them() {
        let mut s = part(&[([8.0, 0.0], 8.0)]);
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 28, "name": "High"}));
        run(&mut s, "sketch.create", json!({"plane": "High", "name": "Upper"}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Top"}, {"sketch": "Upper"}], "operation": "join", "name": "Post"}));
        let loft = s.doc.features.iter().find(|f| f.name == "Post").unwrap();
        assert_eq!(loft.whole_targets, ["Body1"]);
        let at = s.doc.features.iter().position(|f| f.name == "Post").unwrap();
        run(&mut s, "timeline.rollback", json!({"position": at}));
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(names(&s), ["Body1"]);
        close(volume_of(&s, "Body1"), left() + right() + 512.0 * PI);
    }

    /// A revolve joined from the sketch on the boss top: the r3 circle at (15, 5) turned about the
    /// sketch's x axis is a torus (R 5, r 3: 90 pi^2) on Right alone, half of it inside the boss. It
    /// takes the sketch's body as a whole, so it joins Right (Body1 (1)), the piece it stands on.
    #[test]
    fn a_revolve_joins_the_piece_it_stands_on() {
        let mut s = part(&[([15.0, 5.0], 3.0)]);
        run(&mut s, "solid.revolve", json!({"sketch": "Top", "axis": "x", "operation": "join", "name": "Ring"}));
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Ring").unwrap().whole_targets, ["Body1"]);
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        slot(&mut s, 6.0, 10.0, "Slot");
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        close(volume_of(&s, "Body1"), left());
        close(volume_of(&s, "Body1 (1)"), right() + 45.0 * PI * PI);
    }

    /// The slab alone (100 x 60 x 10, z 0..10), and the same slab with the slot at x = 6..10:
    /// Left 56 long, Right 40.
    fn slab() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "center": [0, 0, 5], "name": "Slab"}));
        s
    }

    /// `command` with `params` made on the whole slab, then the slot put in before it (an edit
    /// earlier in the timeline), or (`after`) the slot first and the feature picked on Left's piece.
    fn on_slab(command: &str, params: Value, after: bool) -> Session {
        let mut s = slab();
        if after {
            slot(&mut s, 6.0, 10.0, "Slot");
            run(&mut s, command, params);
        } else {
            run(&mut s, command, params);
            run(&mut s, "timeline.rollback", json!({"position": 1}));
            slot(&mut s, 6.0, 10.0, "Slot");
            run(&mut s, "timeline.rollback", json!({}));
        }
        s.refresh();
        s
    }

    /// Offset Face on the slab's top, picked whole, 3 up: both pieces rise (3 x 56 x 60 and
    /// 3 x 40 x 60). Picked on Left's piece once the slot is in: Left alone.
    #[test]
    fn offset_face_picked_whole_moves_every_piece() {
        for after in [false, true] {
            let s = on_slab("solid.offset_face", json!({"faces": [[-20, 0, 10]], "distance": 3}), after);
            assert_eq!(notes(&s), Vec::<String>::new());
            assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
            close(volume_of(&s, "Body1"), 56.0 * 60.0 * 13.0);
            close(volume_of(&s, "Body1 (1)"), 40.0 * 60.0 * if after { 10.0 } else { 13.0 });
        }
    }

    /// Shell 2 inside opening the slab's top, picked whole: each piece is a tray,
    /// a b h - (a - 4)(b - 4)(h - 2). Picked on Left's piece once the slot is in: Right stays solid.
    #[test]
    fn shell_picked_whole_opens_every_piece() {
        let tray = |a: f64| a * 60.0 * 10.0 - (a - 4.0) * 56.0 * 8.0;
        for after in [false, true] {
            let s = on_slab("solid.shell", json!({"faces": [[-20, 0, 10]], "thickness": 2}), after);
            assert_eq!(notes(&s), Vec::<String>::new());
            assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
            close(volume_of(&s, "Body1"), tray(56.0));
            close(volume_of(&s, "Body1 (1)"), if after { 40.0 * 600.0 } else { tray(40.0) });
        }
    }

    /// Draft 5 deg on the slab's front (y = -30), neutral plane XY, picked whole: each piece's front
    /// tilts by the same wedge, a h^2 tan(5 deg) / 2 (a its length), the same way on both.
    #[test]
    fn draft_picked_whole_tilts_every_piece() {
        let wedge = |a: f64| a * 100.0 * solidcraft_math::det::tan(5f64.to_radians()) / 2.0;
        for after in [false, true] {
            let s = on_slab("solid.draft", json!({"faces": [[-20, -30, 5]], "angle": "5 deg", "neutral": "XY"}), after);
            assert_eq!(notes(&s), Vec::<String>::new());
            assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
            let dl = volume_of(&s, "Body1") - 56.0 * 600.0;
            let dr = volume_of(&s, "Body1 (1)") - 40.0 * 600.0;
            close(dl.abs(), wedge(56.0));
            if after {
                close(dr, 0.0);
            } else {
                close(dr, dl.signum() * wedge(40.0));
            }
        }
    }

    /// Fillet r1 on the slab's top face, picked whole: each piece's four top edges are rounded,
    /// (1 - pi/4) r^2 along each edge, less the four mitred corners, r^3 (5/3 - pi/2) each, where two
    /// of them meet. Picked on Left's piece once the slot is in: Right keeps its edges.
    #[test]
    fn fillet_faces_picked_whole_round_every_piece() {
        let rounded = |a: f64| a * 600.0 - (1.0 - PI / 4.0) * 2.0 * (a + 60.0) + 4.0 * (5.0 / 3.0 - PI / 2.0);
        for after in [false, true] {
            let s = on_slab("solid.fillet", json!({"faces": [[-20, 0, 10]], "radius": 1}), after);
            assert_eq!(notes(&s), Vec::<String>::new());
            assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
            close(volume_of(&s, "Body1"), rounded(56.0));
            close(volume_of(&s, "Body1 (1)"), if after { 40.0 * 600.0 } else { rounded(40.0) });
        }
    }

    /// PF5569's sliver, now kept: a 100 x 100 x 10 slab (z 0..10) joined to a cylinder r30 round
    /// (70, 0), z -10..20; both caps face-extruded 5 out; then a cut x 45..55 put in before the pads
    /// splits the cylinder. The slab's piece (`Body1`) keeps a 112.5 mm2 sliver of each cap (the
    /// disc beyond a chord 25 from its centre) and Body1 (1) the 2274.6 mm2 rest (the disc less the
    /// segment beyond a chord 15). Each cap is every piece, so the pads stand on both: on the sliver
    /// and on the large piece, joined to the piece each stands on.
    #[test]
    fn pf5569_pads_stand_on_the_sliver_and_the_large_piece() {
        use solidcraft_math::det::DetMath;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"}));
        run(&mut s, "sketch.create", json!({"plane": "Mid"}));
        run(&mut s, "sketch.circle.center", json!({"center": [70, 0], "radius": 30}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "join"}));
        let before_pads = s.doc.features.len();
        run(&mut s, "solid.extrude", json!({"face": [70, 0, 20], "distance": 5, "operation": "join", "name": "Top pad"}));
        run(&mut s, "solid.extrude", json!({"face": [70, 0, -10], "distance": 5, "operation": "join", "name": "Bottom pad"}));
        run(&mut s, "timeline.rollback", json!({"position": before_pads}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 120, "height": 30, "corner": [45, -60, -10], "operation": "cut", "targets": ["Body1"]}),
        );
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        let segment = |a: f64| 900.0 * (a / 30.0).det_acos() - a * (900.0 - a * a).sqrt();
        let (sliver, large) = (segment(25.0), 900.0 * PI - segment(15.0));
        assert!((sliver - 112.5).abs() < 0.1 && (large - 2274.6).abs() < 0.1, "{sliver} {large}");
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        // Slab x -50..45, the cylinder's part x < 45 above and below it (20 of its 30), its pads.
        close(volume_of(&s, "Body1"), 95_000.0 + 20.0 * sliver + 10.0 * sliver);
        close(volume_of(&s, "Body1 (1)"), 30.0 * large + 10.0 * large);
    }

    /// Dome 5 high on the slab's top, picked whole: a dome needs one face, so it takes the largest
    /// piece, Left's (56 x 60 against 40 x 60), and its warning names it. It is the dome the same
    /// pick makes on Left's piece once the slot is in (no warning there: the piece is whole).
    #[test]
    fn a_dome_picked_whole_takes_the_largest_piece_and_says_so() {
        let whole = on_slab("solid.dome", json!({"face": [-20, 0, 10], "height": 5, "name": "Cap"}), false);
        let piece = on_slab("solid.dome", json!({"face": [-20, 0, 10], "height": 5, "name": "Cap"}), true);
        assert_eq!(notes(&whole), ["The face split into 2 pieces. This dome uses the largest piece on Body1."]);
        assert_eq!(notes(&piece), Vec::<String>::new());
        assert!(volume_of(&whole, "Body1") > 56.0 * 600.0 + 1.0);
        close(volume_of(&whole, "Body1"), volume_of(&piece, "Body1"));
        close(volume_of(&whole, "Body1 (1)"), 40.0 * 600.0);
    }

    fn feature(s: &Session, name: &str) -> solidcraft_doc::Feature {
        s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no feature `{name}`")).clone()
    }

    fn put_slot_at(s: &mut Session, position: usize, from: f64, to: f64) {
        run(s, "timeline.rollback", json!({"position": position}));
        slot(s, from, to, "Slot");
        run(s, "timeline.rollback", json!({}));
        s.refresh();
    }

    /// The Pocket (the r3 circle at x = 15 on the boss top, cut 5 deep: 45 pi, on Right) made on
    /// another body, Body2 (10 x 10 x 10), then given Body1 by an edit while Body1 is whole: Body1
    /// stands for the whole body, as when the pocket is made on it from the start, so a slot put in
    /// before it leaves the pocket cutting Right. An edit made once the slot is in that keeps
    /// Body1 (4 deep: 36 pi) keeps it whole; one that drops it drops it.
    #[test]
    fn a_target_an_edit_gives_while_the_body_is_whole_follows_its_pieces() {
        let pocket = |distance: f64, targets: &[&str]| json!({"sketch": "Top", "distance": distance, "direction": "negative", "operation": "cut", "targets": targets});
        for redefine in [true, false] {
            let mut s = part(&[([15.0, 0.0], 3.0)]);
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 100, 5], "operation": "new", "name": "Body2"}));
            let mut made = pocket(5.0, &["Body2"]);
            made["name"] = json!("Pocket");
            run(&mut s, "solid.extrude", made);
            assert_eq!(feature(&s, "Pocket").whole_targets, ["Body2"]);
            if redefine {
                run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": pocket(5.0, &["Body1"])}));
            } else {
                run(&mut s, "timeline.edit", json!({"feature": "Pocket", "set": {"targets": ["Body1"]}}));
            }
            assert_eq!(feature(&s, "Pocket").whole_targets, ["Body1"], "redefine {redefine}");
            put_slot_at(&mut s, 4, 6.0, 10.0);
            assert_eq!(notes(&s), Vec::<String>::new(), "redefine {redefine}");
            close(volume_of(&s, "Body1"), left());
            close(volume_of(&s, "Body1 (1)"), right() - 45.0 * PI);
            close(volume_of(&s, "Body2"), 1000.0);
            if redefine {
                run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": pocket(4.0, &["Body1"])}));
            } else {
                run(&mut s, "timeline.edit", json!({"feature": "Pocket", "set": {"targets": ["Body1", "Body2"], "extent.distance": "4 mm"}}));
            }
            s.refresh();
            assert_eq!(feature(&s, "Pocket").whole_targets, if redefine { vec!["Body1"] } else { vec!["Body1", "Body2"] });
            close(volume_of(&s, "Body1 (1)"), right() - 36.0 * PI);
            run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": pocket(4.0, &["Body2"])}));
            assert_eq!(feature(&s, "Pocket").whole_targets, ["Body2"]);
        }
    }

    /// The Shell picked whole on the slab's top, a slot put in before it, then redefined once the
    /// slot is in, 1 thick, picked again on Left's piece alone (`F1:+z#[...]`): picks carry intent,
    /// so the shell narrows to that piece. Left is a tray 1 thick, a b h - (a - 2)(b - 2)(h - 1),
    /// and Right stays solid, 40 x 60 x 10. (Both pieces can't be picked again here: they are on two
    /// bodies, which Shell refuses for picks; the groove below has both on one body.)
    #[test]
    fn a_face_an_edit_picks_again_on_one_piece_narrows_to_it() {
        let tray = |a: f64| a * 600.0 - (a - 2.0) * 58.0 * 9.0;
        let mut s = on_slab("solid.shell", json!({"faces": [[-20, 0, 10]], "thickness": 2, "name": "Shell"}), false);
        let whole = feature(&s, "Shell").whole_faces;
        assert_eq!(whole.len(), 1);
        let stem = whole[0].clone();
        run(&mut s, "timeline.redefine", json!({"feature": "Shell", "command": "solid.shell", "params": {"faces": [[-20, 0, 10]], "thickness": 1}}));
        s.refresh();
        let shell = feature(&s, "Shell");
        assert_eq!(shell.whole_faces, Vec::<String>::new());
        assert_eq!(shell.face_names.len(), 1);
        assert_ne!(shell.face_names[0], stem);
        assert_eq!(solidcraft_doc::naming::strip_piece(&shell.face_names[0]), stem);
        assert_eq!(notes(&s), Vec::<String>::new());
        close(volume_of(&s, "Body1"), tray(56.0));
        close(volume_of(&s, "Body1 (1)"), 40.0 * 600.0);
    }

    /// The groove 4 wide and 4 deep at x = 6..10 across the slab's top (z 8..10 cut out): the top
    /// in two pieces on the one body, Left (x -50..6, 56 x 60) and Right (x 10..50, 40 x 60).
    fn groove(s: &mut Session) {
        run(s, "solid.box", json!({"length": 4, "width": 80, "height": 4, "center": [8, 0, 10], "operation": "cut", "name": "Groove"}));
    }

    /// The Shell 1 thick picked whole on the grooved slab's top, the groove put in before it: both
    /// pieces open. The inside left, 1 in from every kept face: the 6 wide strip under the groove
    /// (x 5..11) for z 1..7, and either side of it up through the open top, z 1..10 (x -49..5 and
    /// 11..49), all 58 deep: 6 x 58 x 6 + 54 x 58 x 9 + 38 x 58 x 9 = 50112, of the body's 60000 -
    /// 4 x 60 x 2 = 59520: 9408. Redefined on both pieces it is the same pick, whole under its whole
    /// name, 9408. Redefined on Right's piece alone it narrows to Right: Left's top is kept, so its
    /// part of the inside stops at z 9 (54 x 58 x 8): 59520 - 46980 = 12540.
    #[test]
    fn a_face_picked_whole_and_picked_again_on_one_piece_of_one_body_is_that_piece() {
        let mut s = slab();
        run(&mut s, "solid.shell", json!({"faces": [[-20, 0, 10]], "thickness": 1, "name": "Shell"}));
        let whole = feature(&s, "Shell").whole_faces;
        assert_eq!(whole.len(), 1);
        let stem = whole[0].clone();
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        groove(&mut s);
        run(&mut s, "timeline.rollback", json!({}));
        s.refresh();
        assert_eq!(names(&s), ["Body1"]);
        close(volume_of(&s, "Body1"), 9408.0);

        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": "Shell", "command": "solid.shell", "params": {"faces": [[-20, 0, 10], [30, 0, 10]], "thickness": 1}}),
        );
        s.refresh();
        assert_eq!(feature(&s, "Shell").whole_faces, whole);
        assert_eq!(feature(&s, "Shell").face_names, [stem.clone(), stem.clone()]);
        assert_eq!(notes(&s), Vec::<String>::new());
        close(volume_of(&s, "Body1"), 9408.0);

        run(&mut s, "timeline.redefine", json!({"feature": "Shell", "command": "solid.shell", "params": {"faces": [[30, 0, 10]], "thickness": 1}}));
        s.refresh();
        let shell = feature(&s, "Shell");
        assert_eq!(shell.whole_faces, Vec::<String>::new());
        assert_eq!(shell.face_names.len(), 1);
        assert_ne!(shell.face_names[0], stem);
        assert_eq!(notes(&s), Vec::<String>::new());
        close(volume_of(&s, "Body1"), 12540.0);
    }

    /// The plane centred on the grooved slab's top (its `TopPlane`), with a 2 x 2 sketch square
    /// about its origin extruded 1 up as `Marker`: the marker's centroid, on the plane's origin.
    fn marker_centre(s: &Session) -> solidcraft_values::Vec3 {
        let st = s.model.state();
        let marker = st.bodies.iter().find(|b| b.name != "Body1").expect("the marker");
        let measured = solidcraft_kernel::measure(&marker.body).unwrap();
        close(measured.volume, 4.0);
        measured.centroid
    }

    fn centred_marker(s: &mut Session, at: f64) {
        run(s, "construct.plane.offset", json!({"base": {"face": [at, 0, 10]}, "offset": 0, "centred": true, "name": "TopPlane"}));
        run(s, "sketch.create", json!({"plane": "TopPlane", "name": "OnPlane"}));
        run(s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [1, 1]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "OnPlane", "distance": 1, "operation": "new", "name": "Marker"}));
        s.refresh();
    }

    fn top_plane_anchor(s: &Session) -> solidcraft_doc::FaceAnchor {
        match &feature(s, "TopPlane").kind {
            solidcraft_doc::FeatureKind::ConstructionPlane { plane } => solidcraft_doc::face_anchor::plane_face_anchor(plane).cloned().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    /// The plane centred on Right's piece of the grooved top, then the slab made 12 high (an edit
    /// earlier in the timeline: the top moves from z 10 to z 12, the groove, z 8..12, still splits
    /// it). The pick, laid on each piece's plane, still lies on Right (x 10..50): the marker stays at
    /// x 30, now z 12.5, with no warning. Then the groove moved to x 32..36, past the pick: the piece
    /// is found by its pick, not by its name, so the plane takes the piece now holding it, Left
    /// (x -50..32, middle -9), with no warning, as main's face extrude cuts the region at its pick.
    #[test]
    fn a_plane_centred_on_a_piece_follows_the_piece_its_pick_lies_on() {
        let mut s = slab();
        groove(&mut s);
        centred_marker(&mut s, 30.0);
        run(&mut s, "timeline.edit", json!({"feature": "Slab", "set": {"height": "12", "center": [0, 0, 6]}}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        let centre = marker_centre(&s);
        assert!((centre.x - 30.0).abs() < 1e-6 && centre.y.abs() < 1e-6 && (centre.z - 12.5).abs() < 1e-6, "{centre:?}");
        run(&mut s, "timeline.edit", json!({"feature": "Groove", "set": {"center": [34, 0, 12]}}));
        s.refresh();
        assert_eq!(notes(&s), Vec::<String>::new());
        let centre = marker_centre(&s);
        assert!((centre.x + 9.0).abs() < 1e-6 && (centre.z - 12.5).abs() < 1e-6, "{centre:?}");
    }

    /// A plane centred on the grooved slab's top, made once the groove is in, on Right's piece (the
    /// smaller) or on Left's: the face is in two pieces on one body, and the plane is the piece
    /// picked alone, centred on it (Right's middle x = 30, Left's x = -22), with no warning.
    #[test]
    fn a_plane_centred_on_a_piece_of_a_face_split_on_one_body_is_that_piece_alone() {
        for (at, x) in [(30.0, 30.0), (-20.0, -22.0)] {
            let mut s = slab();
            groove(&mut s);
            centred_marker(&mut s, at);
            assert_eq!(notes(&s), Vec::<String>::new(), "{at}");
            assert!(top_plane_anchor(&s).target.piece, "{at}");
            let centre = marker_centre(&s);
            assert!((centre.x - x).abs() < 1e-6 && centre.y.abs() < 1e-6 && (centre.z - 10.5).abs() < 1e-6, "{at}: {centre:?} vs {x}");
        }
    }

    /// Saved and opened again, a feature keeps the targets and faces it took whole: the Pocket on
    /// Body1 (45 pi out of Right once the slot is in) and the Shell 2 thick on the slab's top (a tray
    /// of each piece). The slot is put in after the design is opened again, and the design saved and
    /// opened once more gives the same volumes, evaluated from nothing.
    #[test]
    fn whole_targets_and_faces_are_saved_and_read_back() {
        let reopen = |s: &Session| Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
        let mut s = part(&[([15.0, 0.0], 3.0)]);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Top", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Body1"], "name": "Pocket"}),
        );
        let mut s = reopen(&s);
        assert_eq!(feature(&s, "Pocket").whole_targets, ["Body1"]);
        put_slot_at(&mut s, 3, 6.0, 10.0);
        for s in [&s, &reopen(&s)] {
            assert_eq!(notes(s), Vec::<String>::new());
            close(volume_of(s, "Body1"), left());
            close(volume_of(s, "Body1 (1)"), right() - 45.0 * PI);
        }

        let tray = |a: f64| a * 60.0 * 10.0 - (a - 4.0) * 56.0 * 8.0;
        let mut s = slab();
        run(&mut s, "solid.shell", json!({"faces": [[-20, 0, 10]], "thickness": 2, "name": "Shell"}));
        let whole = feature(&s, "Shell").whole_faces;
        assert_eq!(whole.len(), 1);
        let mut s = reopen(&s);
        assert_eq!(feature(&s, "Shell").whole_faces, whole);
        put_slot_at(&mut s, 1, 6.0, 10.0);
        for s in [&s, &reopen(&s)] {
            assert_eq!(notes(s), Vec::<String>::new());
            close(volume_of(s, "Body1"), tray(56.0));
            close(volume_of(s, "Body1 (1)"), tray(40.0));
        }

        // A plane centred on Right's piece of the grooved top keeps `piece` and its pick.
        let mut s = slab();
        groove(&mut s);
        centred_marker(&mut s, 30.0);
        let anchor = top_plane_anchor(&s);
        assert!(anchor.target.piece);
        for s in [&reopen(&s), &reopen(&reopen(&s))] {
            assert_eq!(top_plane_anchor(s).target, anchor.target);
            assert_eq!(notes(s), Vec::<String>::new());
            assert!((marker_centre(s).x - 30.0).abs() < 1e-6);
        }
    }

    /// All or none: Shell 3 on the slab's top, picked whole, with a slot at x = 43.5..45.5 put in
    /// before it. Right is 4.5 long, too short for two 3 mm walls, so the shell fails there and
    /// shells neither piece: both stay as the slot left them, 93.5 and 4.5 long.
    #[test]
    fn a_shell_that_fails_on_one_piece_changes_neither() {
        let mut s = slab();
        run(&mut s, "solid.shell", json!({"faces": [[-20, 0, 10]], "thickness": 3, "name": "Shell"}));
        put_slot_at(&mut s, 1, 43.5, 45.5);
        let id = feature(&s, "Shell").id;
        let error = s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone());
        assert!(error.is_some(), "{:?}", notes(&s));
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        close(volume_of(&s, "Body1"), 93.5 * 600.0);
        close(volume_of(&s, "Body1 (1)"), 4.5 * 600.0);
    }

    /// A plane centred on the boss top made once the slot is in, on Left's piece or on Right's, is
    /// that piece alone: no warning, centred on the piece (Left's centroid at
    /// x = -(2/3) 364^(3/2) / area, Right's at (2/3) 300^(3/2) / area), as a Dome picked on a piece is.
    #[test]
    fn a_plane_centred_on_a_piece_after_the_split_is_that_piece_alone() {
        for (at, x) in
            [(-5.0, -(2.0 / 3.0) * (364f64 * 364f64.sqrt()) / strip(-20.0, 6.0)), (15.0, (2.0 / 3.0) * (300f64 * 300f64.sqrt()) / strip(10.0, 20.0))]
        {
            let mut s = part(&[]);
            slot(&mut s, 6.0, 10.0, "Slot");
            run(&mut s, "construct.plane.offset", json!({"base": {"face": [at, 0, 20]}, "offset": 0, "centred": true, "name": "TopPlane"}));
            run(&mut s, "sketch.create", json!({"plane": "TopPlane", "name": "OnPlane"}));
            run(&mut s, "sketch.finish", json!({}));
            s.refresh();
            assert_eq!(notes(&s), Vec::<String>::new(), "{at}");
            let anchor = match &feature(&s, "TopPlane").kind {
                solidcraft_doc::FeatureKind::ConstructionPlane { plane } => solidcraft_doc::face_anchor::plane_face_anchor(plane).cloned().unwrap(),
                other => panic!("{other:?}"),
            };
            assert!(anchor.target.piece, "{at}");
            let st = s.model.state();
            let largest = s.doc.anchored_largest_piece(&st, &anchor.target).unwrap();
            assert_eq!(largest.pieces, 1, "{at}");
            let centre = solidcraft_doc::face_anchor::face_centroid(largest.body, &[largest.index]).unwrap();
            assert!((centre.x - x).abs() < 1e-6 && centre.y.abs() < 1e-6, "{at}: {centre:?} vs {x}");
        }
    }
}

/// A cylinder of radius 20, 60 high, hollowed 2.4 with nothing open, and a blind hole of radius 2.4
/// from its top to z = 40 at x = 17, whose floor lies partly in the cavity. Its top moved down short
/// of that floor takes just what it passes. Moved past it, no step of the floor may stay above the
/// new top (scx PF8465): the whole solid as cut off there, or a refusal in words that leaves the part
/// as it was. The volumes are those of the solid cut off at z = 50, 39.5 and 30.
#[test]
fn a_top_moved_down_past_a_holes_floor_in_a_cavity_leaves_no_step() {
    const WHOLE: f64 = 21524.099679;
    for (down, want, may_refuse) in [(10., 16445.980429, false), (20.5, 13533.679559, true), (30., 10840.455009, true)] {
        for (command, params) in [
            ("solid.offset_face", json!({"faces": [[-5, 0, 60]], "body": "Part", "distance": -down})),
            ("solid.transform_face", json!({"face": [-5, 0, 60], "body": "Part", "translate": [0, 0, -down]})),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "body_name": "Part"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 2.4], "radius": 17.6, "height": 55.2, "operation": "cut"}));
            run(&mut s, "solid.cylinder", json!({"base": [17, 0, 40], "radius": 2.4, "height": 25, "operation": "cut"}));
            assert!((body_volume(&mut s, "Part") - WHOLE).abs() < 1e-4);
            let moved = s.execute(command, &params);
            let got = body_volume(&mut s, "Part");
            match moved {
                Ok(out) if out["error"].is_null() => assert!((got - want).abs() < 1e-4, "{command} by {down}: {got}, wanted {want}"),
                refused => assert!(may_refuse && (got - WHOLE).abs() < 1e-4, "{command} by {down}: {got}, {refused:?}"),
            }
        }
    }
}

/// The same fault at the outline of the moved face: a cylinder of radius 20, 60 high, with a shelf cut
/// at its side down to z = 40 and a closed void of 4 x 4 x 4. Its top moved down by 30, past both,
/// leaves the cylinder 30 high and what stood under the shelf, 10 higher, or is refused in words and leaves
/// the part as it was (scx PF8465).
///
/// Test change: the shelf's strip had to go too. A face moved past the one beside it cuts its own area alone
/// and leaves that one standing (scx D129, Brett's answer), as Press/Pull does: Offset Face builds that, Transform
/// Face refuses it still (scx PF8482).
#[test]
fn a_top_moved_down_past_a_shelf_at_its_edge_leaves_no_step() {
    // the segment of the disc past x = 12: its sector less its triangle
    let segment = 400. * 0.6_f64.det_acos() - 12. * 16.;
    let left = PI * 400. * 30. + segment * 10.;
    for (command, params) in [
        ("solid.offset_face", json!({"faces": [[-15, 0, 60]], "body": "Part", "distance": -30})),
        ("solid.transform_face", json!({"face": [-15, 0, 60], "body": "Part", "translate": [0, 0, -30]})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"corner": [12, -30, 40], "length": 20, "width": 60, "height": 40, "operation": "cut"}));
        run(&mut s, "solid.box", json!({"corner": [-2, -2, 45], "length": 4, "width": 4, "height": 4, "operation": "cut"}));
        let before = body_volume(&mut s, "Part");
        let moved = s.execute(command, &params);
        let got = body_volume(&mut s, "Part");
        match moved {
            Ok(out) if out["error"].is_null() => assert!((got - left).abs() < 1e-4, "{command}: {got}, wanted {left}"),
            refused => assert!((got - before).abs() < 1e-6, "{command}: {got}, {refused:?}"),
        }
    }
}

/// A block 40 x 40 x 60 with a pocket 16 x 16 down to z = 40, and a block 10 high on the pocket's floor
/// against one of its walls. The part's top is moved down by 15, to z = 45. A block that fills the wall
/// from neighbour to neighbour is a step of it and is cut at the new top, as the same solid drawn as a
/// stepped pocket is; one that ends short of the next wall stands, 5 above the new top (behaviour
/// decision 167). Under the new top the part is 40 x 40 x 45 less the pocket's 16 x 16 x 5.
#[test]
fn a_top_moved_down_past_a_step_in_a_pocket_cuts_only_a_step_that_spans_its_wall() {
    let bare = 1600. * 45. - 256. * 5.;
    let cut = |x: i32, z: i32, length: i32| json!({"corner": [x, 12, z], "length": length, "width": 16, "height": 60 - z, "operation": "cut"});
    let on_the_floor = |y: i32, width: i32| json!({"corner": [12, y, 40], "length": 6, "width": width, "height": 10, "operation": "join"});
    let pocket = || cut(12, 40, 16);
    for (name, steps, want) in [
        ("spans the wall", [pocket(), on_the_floor(12, 16)], bare + 6. * 16. * 5.),
        ("a stepped pocket", [cut(12, 50, 16), cut(18, 40, 10)], bare + 6. * 16. * 5.),
        ("in a corner", [pocket(), on_the_floor(12, 10)], bare + 6. * 10. * 10.),
        ("mid-wall", [pocket(), on_the_floor(15, 10)], bare + 6. * 10. * 10.),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 60, "body_name": "Part"}));
        for step in steps {
            run(&mut s, "solid.box", step);
        }
        run(&mut s, "solid.offset_face", json!({"faces": [[5, 5, 60]], "body": "Part", "distance": -15}));
        let got = body_volume(&mut s, "Part");
        assert!((got - want).abs() < 1e-6, "{name}: {got}, wanted {want}");
    }
}

/// A lug 8 thick: square at x = 0, its sides leaning in by some degrees, its tip a round of radius 5 about
/// (60, 0) that is tangent to both. One side is moved back, and out. The tip goes along: it keeps its
/// radius and stays tangent to both sides (behaviour decision 169).
///
/// Across the line midway between the two sides the lug is the same above and below: half as wide at
/// x = 0 as the sides are apart there, `w`. The tip's centre is on that line where the sides are the
/// radius away, and the area is the four-sided part up to the tangent points and the arc's segment.
#[test]
fn a_lugs_round_tip_follows_the_side_that_is_moved() {
    const TIP: f64 = 5.0;
    for (lean, by) in [(2.0_f64, -1.5), (2.0, 0.5), (3.0, -0.5), (5.0, -1.5), (5.0, 0.5)] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let slope = sin / cos;
        let (x, y) = (60.0 + TIP * sin, TIP * cos);
        let half = y + x * slope;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[x, -y], [0, -half], [0, half], [x, y]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [x, y], "through": [65, 0], "end": [x, -y]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "operation": "new", "body_name": "Lug"}));
        let section = |w: f64| {
            let to = (w - TIP / cos) / slope + TIP * sin;
            (w + y) * to + TIP * TIP * (PI / 2.0 - lean.to_radians()) - TIP * cos * TIP * sin
        };
        assert!((body_volume(&mut s, "Lug") - 8.0 * section(half)).abs() < 1e-6, "{lean} degrees as drawn");
        run(&mut s, "solid.offset_face", json!({"faces": [[20, half - 20.0 * slope, 4]], "body": "Lug", "distance": by}));
        let (got, want) = (body_volume(&mut s, "Lug"), 8.0 * section(half + by / (2.0 * cos)));
        assert!((got - want).abs() < 1e-6, "{lean} degrees, moved by {by}: {got}, wanted {want}");
    }
}

/// An outline of a big round end of radius `big` about the origin and a small one of radius 5 about (40, 0),
/// 6 thick, with the two straight sides tangent to both; `(sin, cos)` is the upper side's normal.
fn a_link(big: f64, [sin, cos]: [f64; 2]) -> Session {
    let mut s = Session::default();
    let (a, b) = ([big * sin, big * cos], [40.0 + 5.0 * sin, 5.0 * cos]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [a, b]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": b, "through": [45, 0], "end": [b[0], -b[1]]}));
    run(&mut s, "sketch.line", json!({"points": [[b[0], -b[1]], [a[0], -a[1]]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [a[0], -a[1]], "through": [-big, 0], "end": a}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 6, "operation": "new", "body_name": "Link"}));
    s
}

/// A round end that turns through half a turn or more is the boss the sides run into, and stays where it
/// was drawn when Offset Face moves a side (behaviour decision 169), and with it the smaller end of the
/// same link: moved out, the side ends in a step on each end's old tangent point; moved in, it cuts
/// both. Truth from the drawn sizes.
///
/// Test change: this wanted the link's small end, under half a turn, to follow the side as a lug's tip
/// does. Main keeps both ends of a link (#37343), and scx does so since 0e7e87b547 (PF8061).
///
/// With `length` the side between the two tangent points, a side moved by `by` adds or takes the strip
/// `length x by`. Moved in, it also cuts each end beyond its tangent point: half of the segment of the
/// circle of radius `q` that lies past the chord `q + by` from its centre. The slot's sides are 40 long,
/// the link's `40 cos`, its centres being 40 apart and its sides leaning by the angle of `sin`.
#[test]
fn a_round_end_of_half_a_turn_or_more_stays_when_a_side_is_moved() {
    let sin = 5.0_f64 / 40.0;
    let cos = (1.0 - sin * sin).sqrt();
    let turn = 2.0 * sin.det_acos();
    // The link: the sides' two trapezoids between the ends' radii, and the two sectors.
    let link = 40.0 * cos * (10.0 + 5.0) + (2.0 * PI - turn) / 2.0 * 100.0 + turn / 2.0 * 25.0;
    let slot = 400.0 + 25.0 * PI;
    for by in [2.0_f64, 0.5, -0.5, -2.0] {
        for (what, big, normal, face, drawn, length) in [
            ("link", 10.0, [sin, cos], [20.0 + 7.5 * sin, 7.5 * cos, 3.0], link, 40.0 * cos),
            ("slot", 5.0, [0.0, 1.0], [20.0, 5.0, 3.0], slot, 40.0),
        ] {
            let mut s = a_link(big, normal);
            assert!((body_volume(&mut s, "Link") - 6.0 * drawn).abs() < 1e-6, "{what} as drawn");
            run(&mut s, "solid.offset_face", json!({"faces": [face], "body": "Link", "distance": by}));
            let cut = |q: f64| {
                let t = ((q + by.min(0.0)) / q).det_acos();
                q * q * (t - t.det_sin() * t.det_cos()) / 2.0
            };
            let want = 6.0 * (drawn + length * by - cut(big) - cut(5.0));
            let got = body_volume(&mut s, "Link");
            assert!((got - want).abs() < 1e-6, "{what}, moved by {by}: {got}, wanted {want}");
        }
    }
}

/// A boss of 10 x 10 x 10 on a plate of 40 x 40 x 20, its top offset down into the plate past a closed
/// void: a pocket of 10 x 10 is left where the boss stood, as deep as the top went below the plate's.
/// Round 41 built this too: it must not be refused with the parts above.
#[test]
fn a_boss_with_a_void_offset_into_its_plate_leaves_a_pocket() {
    for (boss, void, down, want) in [
        // The void in the plate, z 12 to 16; the top ends at z = 8.
        ([15, 15, 20], [18, 18, 12], 22., 32000. - 100. * 12.),
        // The void in the boss, z 23 to 27; the top ends at z = 16.
        ([15, 15, 20], [18, 18, 23], 14., 32000. - 100. * 4.),
        // The boss flush with the plate's side: the pocket is open there.
        ([0, 15, 20], [3, 18, 12], 22., 32000. - 100. * 12.),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": boss, "length": 10, "width": 10, "height": 10, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": void, "length": 4, "width": 4, "height": 4, "operation": "cut"}));
        let top = [boss[0] + 5, boss[1] + 5, 30];
        let out = run(&mut s, "solid.offset_face", json!({"faces": [top], "body": "Plate", "distance": -down}));
        assert!(out["error"].is_null(), "{boss:?}, {void:?}: {out}");
        let got = body_volume(&mut s, "Plate");
        assert!((got - want).abs() < 1e-6, "{boss:?}, {void:?}: {got}, wanted {want}");
    }
}

/// A plate of 40 x 40 x 5 with a pin on it: a stem of radius 3 to z = 8, a head of radius 6 to z = 10.
/// The plate's top moved up under the head leaves the rest of the stem. Moved up to z = 15 it takes
/// the whole pin in, with no pit where the head stood: a block 15 high, or a refusal in words that
/// leaves the part as it was (scx PF8465).
#[test]
fn a_plate_raised_past_the_head_of_a_pin_on_it_leaves_no_pit() {
    let (stem, head) = (9. * PI, 36. * 2. * PI);
    for (up, want, may_refuse) in [(2., 1600. * 7. + stem + head, false), (10., 1600. * 15., true)] {
        for (command, params) in [
            ("solid.offset_face", json!({"faces": [[-15, -15, 5]], "body": "Plate", "distance": up})),
            ("solid.transform_face", json!({"face": [-15, -15, 5], "body": "Plate", "translate": [0, 0, up]})),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 5, "body_name": "Plate"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 5], "radius": 3, "height": 3, "operation": "join"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 8], "radius": 6, "height": 2, "operation": "join"}));
            let before = body_volume(&mut s, "Plate");
            assert!((before - (8000. + 3. * stem + head)).abs() < 1e-4, "{before}");
            let moved = s.execute(command, &params);
            let got = body_volume(&mut s, "Plate");
            match moved {
                Ok(out) if out["error"].is_null() => assert!((got - want).abs() < 1e-4, "{command} by {up}: {got}, wanted {want}"),
                refused => assert!(may_refuse && (got - before).abs() < 1e-6, "{command} by {up}: {got}, {refused:?}"),
            }
        }
    }
}

/// The area under the circle of radius `r` about (25, 0) from 10 to 40: by Pappus the part of
/// [`turned_under_an_arc`] is 25 times its angle times this, as what is odd about 25 cancels.
fn under_the_arc(r: f64) -> f64 {
    15.0 * (r * r - 225.0).sqrt() + r * r * (15.0 / r).det_asin()
}

/// #36371's part: an arc of radius 25 through (40, 20), (25, 25) and (10, 20), closed by three lines
/// and turned `degrees` about Z. It hangs below the XY plane.
fn turned_under_an_arc(degrees: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 20], [10, 0], [40, 0], [40, 20]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [40, 20], "through": [25, 25], "end": [10, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": format!("{degrees} deg")}));
    s
}

/// Moves the top of [`turned_under_an_arc`] at `pick` by `d` and checks the part: its six faces, and
/// the volume under the arc of radius `25 + d`, which carries on round its circle to both walls. The
/// moved face is held to 1e-5 mm over an area under 50 · 33 times the angle.
#[track_caller]
fn moves_the_arc_top(degrees: f64, pick: [f64; 3], d: f64) {
    let mut s = turned_under_an_arc(degrees);
    run(&mut s, "solid.offset_face", json!({"body": "Body1", "faces": [pick], "distance": d}));
    s.refresh();
    assert!(
        s.model.results.iter().all(|r| r.error.is_none()),
        "{degrees}, {d}: {:?}",
        s.model.results.iter().map(|r| (&r.name, &r.error, &r.warning)).collect::<Vec<_>>()
    );
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "{degrees}, {d}");
    let body = &state.body("Body1").unwrap().body;
    assert_eq!(body.face_count(), 6, "{degrees}, {d}");
    let angle = degrees.to_radians();
    let (v, want) = (solidcraft_kernel::measure(body).unwrap().volume, 25.0 * angle * under_the_arc(25.0 + d));
    assert!((v - want).abs() < 0.02 * angle, "{degrees}, {d}: {v} vs {want}");
}

/// #36371: the torus-like top of a quarter turn, moved by itself, was refused at every distance,
/// while the full turn built. The issue's part and pick, out 1 and in 1: 28834.40 and 26306.94 mm³.
#[test]
fn offset_face_moves_the_torus_like_top_of_a_quarter_turn() {
    for d in [1.0, -1.0] {
        moves_the_arc_top(90.0, [27.522139848351216, 23.31402341013513, -22.41573637096966], d);
    }
}

/// #36371: the same top at other angles, out 1, in 1 and out 0.01, picked 35.5 from the axis in the
/// middle of the turn.
#[test]
fn offset_face_moves_the_torus_like_top_of_every_part_turn() {
    for d in [1.0, -1.0, 0.01] {
        for degrees in [30.0_f64, 155.0, 180.0, 270.0] {
            let (at, high) = (degrees.to_radians() / 2.0, (625.0_f64 - 110.25).sqrt());
            moves_the_arc_top(degrees, [35.5 * at.det_cos(), 35.5 * at.det_sin(), -high], d);
        }
    }
}

/// #35553: a sketch authored in an assembly component on a face of one of its own child or nested
/// descendant parts keeps its live placement relative to that assembly, so an earlier
/// `CapturePosition` move of the part or its intermediate subassembly moves the sketch plane and
/// its projected edges with the face (while moving the assembly itself still moves the sketch
/// rigidly with it).
#[test]
fn sketch_on_nested_part_face_follows_earlier_capture_position_of_parent_component() {
    let inspect_planes_and_circle = |s: &mut Session, sk: u64| -> ([f64; 3], [f64; 3], [f64; 3]) {
        let info = run(s, "sketch.inspect", json!({"sketch": sk}));
        let read_pt = |v: &Value| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap()];
        let local_origin = read_pt(&info["plane"]["origin"]);
        let world_origin = read_pt(&info["world_plane"]["origin"]);
        let world = s.world_state().unwrap();
        let ss = world.sketch(sk).unwrap();
        let p = ss.plane;
        let c2 = ss
            .sketch
            .curves
            .iter()
            .find_map(|c| match c.kind {
                solidcraft_sketch::CurveKind::Circle { c, .. } => ss.sketch.point(c),
                _ => None,
            })
            .expect("projected circle");
        let w = p.origin + p.x * c2.x + p.y * c2.y;
        (local_origin, world_origin, [w.x, w.y, w.z])
    };
    let assert_pt = |got: [f64; 3], want: [f64; 3], label: &str| {
        for i in 0..3 {
            assert!((got[i] - want[i]).abs() < 1e-5, "{label}: got {got:?}, want {want:?}");
        }
    };

    // 1. Exact #35553 two-level hierarchy: Asm -> Sub -> Pin.
    let mut s = Session::default();
    let asm = run(&mut s, "component.create", json!({"name": "Asm", "parent": 0, "grounded": false}));
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    let asm_occ = asm["occurrence"].as_u64().unwrap();
    let sub_occ = sub["occurrence"].as_u64().unwrap();
    let pin_occ = pin["occurrence"].as_u64().unwrap();
    let cyl = run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": asm["component"], "occurrence": asm_occ}));
    let sk =
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10], "path": [asm_occ, sub_occ, pin_occ]}, "project_edges": true}))["sketch"]
            .as_u64()
            .unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let (l0, w0, c0) = inspect_planes_and_circle(&mut s, sk);
    assert_pt(l0, [0.0, 0.0, 10.0], "initial local origin");
    assert_pt(w0, [0.0, 0.0, 10.0], "initial world origin");
    assert_pt(c0, [0.0, 0.0, 10.0], "initial circle");

    // Roll back before the sketch, rotate Sub by pi around (3, 0, 0), capture position, roll forward.
    run(&mut s, "timeline.roll_to", json!({"feature": cyl}));
    run(&mut s, "occurrence.drag", json!({"path": [asm_occ, sub_occ], "rotate": {"origin": [3, 0, 0], "axis": [0, 0, 1], "angle": PI}}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "timeline.roll_to_end", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let (l1, w1, c1) = inspect_planes_and_circle(&mut s, sk);
    assert_pt(l1, [6.0, 0.0, 10.0], "nested sketch local origin follows earlier CapturePosition of Sub");
    assert_pt(w1, [6.0, 0.0, 10.0], "nested sketch world origin follows earlier CapturePosition of Sub");
    assert_pt(c1, [6.0, 0.0, 10.0], "nested projected circle follows earlier CapturePosition of Sub");
    assert!(s.model.state().sketch(sk).unwrap().sketch.links.iter().all(|l| !l.lost), "projected link stays live");

    // Moving Asm itself keeps the sketch fixed in Asm's local frame and moves its world plane rigidly.
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": asm_occ, "translate": [20, 0, 0], "capture": true}));
    let (l2, w2, c2) = inspect_planes_and_circle(&mut s, sk);
    assert_pt(l2, [6.0, 0.0, 10.0], "moving Asm keeps sketch local origin fixed inside Asm");
    assert_pt(w2, [26.0, 0.0, 10.0], "moving Asm moves sketch world plane rigidly with Asm");
    assert_pt(c2, [26.0, 0.0, 10.0], "moving Asm moves projected circle rigidly with Asm");

    // A later timeline CapturePosition of Sub (after the sketch) must not move the earlier sketch.
    run(&mut s, "occurrence.move", json!({"occurrence": sub_occ, "translate": [0, 15, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    let (l3, w3, c3) = inspect_planes_and_circle(&mut s, sk);
    assert_pt(l3, [6.0, 0.0, 10.0], "post-sketch CapturePosition of Sub does not retroactively move earlier sketch");
    assert_pt(w3, [26.0, 0.0, 10.0], "post-sketch CapturePosition of Sub does not shift earlier world plane");
    assert_pt(c3, [26.0, 0.0, 10.0], "post-sketch CapturePosition of Sub does not shift earlier projected circle");

    // 2. One-level hierarchy (Asm -> Pin) + sketch.redefine onto Pin's face with a timeline CapturePosition before the sketch.
    let mut s = Session::default();
    let asm = run(&mut s, "component.create", json!({"name": "Asm", "parent": 0, "grounded": false}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    let asm_occ = asm["occurrence"].as_u64().unwrap();
    let pin_occ = pin["occurrence"].as_u64().unwrap();
    let cyl = run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": asm["component"], "occurrence": asm_occ}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": {"face": [0, 0, 10], "path": [asm_occ, pin_occ]}}));
    run(&mut s, "timeline.roll_to", json!({"feature": cyl}));
    run(&mut s, "occurrence.move", json!({"occurrence": pin_occ, "translate": [12, -4, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "timeline.roll_to_end", json!({}));
    let info = run(&mut s, "sketch.inspect", json!({"sketch": sk}));
    let o = info["world_plane"]["origin"].as_array().unwrap();
    assert_pt([o[0].as_f64().unwrap(), o[1].as_f64().unwrap(), o[2].as_f64().unwrap()], [12.0, -4.0, 10.0], "redefined 1-level sketch follows Pin");
}

/// Every body's volume and the height of its centre of mass, after `s` is computed again without a
/// failed feature.
fn volumes_and_heights(s: &mut Session) -> std::collections::BTreeMap<String, [f64; 2]> {
    run(s, "timeline.compute_all", json!({}));
    let failed: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert_eq!(failed, Vec::<String>::new());
    let measured = run(s, "inspect.measure", json!({}));
    let number = |v: &Value| v.as_f64().unwrap();
    let bodies = measured["bodies"].as_array().unwrap().iter();
    bodies.map(|b| (b["name"].as_str().unwrap().to_owned(), [number(&b["volume_mm3"]), number(&b["center_of_mass"][2])])).collect()
}

fn two_sided_caps_design() -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/two-sided-caps-0.18.2.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// What `two-sided-caps-0.18.2.sc` holds: 20 x 20 posts, each a two-sided extrude with both caps on
/// one side of its sketch. From the sketch plane a pin of radius 1 goes up to the cap at -33 of
/// `Split` (a 4 wide slot cuts it in two) and of `Grooved` (the slot goes from -34.5 up). `Shelled`,
/// 38 to 42, has 1 mm walls and is open at 38. `Rounded`, -36 to -33, has a round of 0.5 on an edge
/// at -33.
fn check_two_sided_caps(s: &mut Session) {
    let found = volumes_and_heights(s);
    let shelled = 1600.0 - 18.0 * 18.0 * 3.0;
    let rounded = 1200.0 - (1.0 - PI / 4.0) * 0.25 * 20.0;
    for (body, volume, height) in [
        ("Pin to split", 33.0 * PI, Some(-16.5)),
        ("Pin to grooved", 33.0 * PI, Some(-16.5)),
        ("Shelled", shelled, Some((1600.0 * 40.0 - 18.0 * 18.0 * 3.0 * 39.5) / shelled)),
        ("Rounded", rounded, None),
    ] {
        let [got, at] = found[body];
        assert!((got - volume).abs() < 1e-6 * volume, "{body}: {got} mm³, not {volume}");
        assert!(height.is_none_or(|height| (at - height).abs() < 1e-6), "{body}: its centre is at {at}, not {height:?}");
    }
    // the round takes material at -33, above the middle of the post
    assert!(found["Rounded"][1] < -34.5, "{:?}", found["Rounded"]);
}

/// #37119: 0.18.2 gave both caps of such an extrude one name, `F2:bottom#1` and `F2:bottom#2`. They
/// are `F2:bottom` and `F2:top` now. The shell and the round failed on open, and the pins went to
/// the other cap, 3 mm longer, without a word.
#[test]
fn a_0_18_2_design_finds_the_cap_it_picked_of_two_with_one_name() {
    check_two_sided_caps(&mut two_sided_caps_design());
}

/// The upper cap of `Grooved` told apart by the faces around it alone, as 0.18.2 named a cap where no
/// piece of the other one has the same faces around it.
#[test]
fn two_caps_with_one_old_name_are_told_apart_by_the_point_picked() {
    let mut s = two_sided_caps_design();
    let old = "F13:bottom#[F13:side:l2,F14:+x]";
    let mut doc = (*s.doc).clone();
    let pin = doc.features.iter_mut().find(|f| f.name == "Pin to grooved").unwrap();
    assert_eq!(pin.face_names.len(), 1);
    pin.face_names = vec![old.into()];
    pin.old_cap_names = vec![old.into()];
    s.set_doc(doc);
    s.refresh();
    check_two_sided_caps(&mut s);
}

/// Opened, a 0.18.2 design has the caps' names of today, with nothing unsaved, and saves no other. So
/// a post moved until its lower cap lies where the upper one was picked takes the pin along: from -36
/// and -33 to -33 and -30.
#[test]
fn a_0_18_2_design_keeps_its_caps_when_an_edit_moves_them() {
    let mut s = two_sided_caps_design();
    assert!(!s.document_differs());
    let saved = s.doc.to_json();
    for old in ["F2:bottom#2", "F7:top#1", "F10:bottom#2", "F13:bottom#2", "old_cap_names"] {
        assert!(!saved.contains(old), "{old}");
    }
    for (post, pin) in [("Split", "Pin to split"), ("Grooved", "Pin to grooved")] {
        run(&mut s, "timeline.edit", json!({"feature": post, "set": {"extent.distance": -33, "extent.distance2": -30}}));
        let [got, _] = volumes_and_heights(&mut s)[pin];
        assert!((got - 30.0 * PI).abs() < 1e-6 * got, "{pin}: {got} mm³, not {}", 30.0 * PI);
    }
}

/// A cap picked today keeps to its name when an edit moves the other cap to where it was picked:
/// the post 38 to 42 becomes 42 to 46, and the pin up to its upper cap goes from 42 to 46.
#[test]
fn a_cap_picked_today_is_not_taken_for_the_other_one() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let post = json!({"sketch": "Outline", "distance": 42, "distance2": -38, "operation": "new", "name": "Post", "body_name": "Post"});
    run(&mut s, "solid.extrude", post);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let pin = json!({"sketch": "Circle", "distance": 10, "to": [5, 0, 42], "operation": "new", "name": "Pin", "body_name": "Pin"});
    run(&mut s, "solid.extrude", pin);
    for (distances, height) in [([42, -38], 42.0), ([46, -42], 46.0)] {
        run(&mut s, "timeline.edit", json!({"feature": "Post", "set": {"extent.distance": distances[0], "extent.distance2": distances[1]}}));
        let [got, _] = volumes_and_heights(&mut s)["Pin"];
        assert!((got - height * PI).abs() < 1e-6 * got, "{got} mm³, not {}", height * PI);
    }
}

/// The same for a cap a slot cuts, whose name says the faces around it: the slot goes through the
/// upper end only, from 40 to 44, and through the lower one once the post is 42 to 46.
#[test]
fn a_slotted_cap_picked_today_is_not_taken_for_the_other_one() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let post = json!({"sketch": "Outline", "distance": 42, "distance2": -38, "operation": "new", "name": "Post", "body_name": "Post"});
    run(&mut s, "solid.extrude", post);
    let slot = json!({"corner": [-2, -20, 40], "length": 4, "width": 40, "height": 4, "operation": "cut", "targets": ["Post"], "name": "Slot"});
    run(&mut s, "solid.box", slot);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let pin = json!({"sketch": "Circle", "distance": 10, "to": [5, 0, 42], "operation": "new", "name": "Pin", "body_name": "Pin"});
    run(&mut s, "solid.extrude", pin);
    assert!(s.doc.features.iter().any(|f| f.face_names.iter().any(|n| n.starts_with("F2:top#["))), "the slot is in the cap's name");
    for (distances, height) in [([42, -38], 42.0), ([46, -42], 46.0)] {
        run(&mut s, "timeline.edit", json!({"feature": "Post", "set": {"extent.distance": distances[0], "extent.distance2": distances[1]}}));
        let [got, _] = volumes_and_heights(&mut s)["Pin"];
        assert!((got - height * PI).abs() < 1e-6 * got, "{got} mm³, not {}", height * PI);
    }
}

/// `two-sided-caps-pins-off-0.18.2.sc` has pins up to a cap of two posts, 38 to 42 above their sketch,
/// and the pins are suppressed: `Split up` to 42 and `Split low` to 38 on a post a 4 mm slot cuts in
/// two, `Grooved up` to 42 on one with that slot from 40 up. Each pin follows its cap when the posts
/// are moved, whether it is switched on before that or after it. So does it where the post was
/// suppressed too, and its caps can be told only once it is switched on, moved already.
#[test]
fn a_pin_switched_on_in_a_0_18_2_design_keeps_to_its_cap() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/two-sided-caps-pins-off-0.18.2.sc");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut design: Value = serde_json::from_reader(zip.by_name("document.json").unwrap()).unwrap();
    for f in design["features"].as_array_mut().unwrap() {
        if ["Split", "Split slot", "Grooved", "Grooved slot"].iter().any(|name| f["name"] == *name) {
            f["suppressed"] = json!(true);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let posts_off = dir.path().join("posts-off.json");
    std::fs::write(&posts_off, design.to_string()).unwrap();

    let on = |s: &mut Session, names: &[&str]| {
        names.iter().for_each(|name| {
            run(s, "timeline.suppress", json!({"feature": name, "suppressed": false}));
        });
    };
    let moved = |s: &mut Session, posts: &[&str], by: f64| {
        for post in posts {
            run(s, "timeline.edit", json!({"feature": post, "set": {"extent.distance": 42.0 + by, "extent.distance2": -38.0 - by}}));
        }
    };
    let check = |s: &mut Session, pins: &[&str], by: f64, when: &str| {
        let found = volumes_and_heights(s);
        for pin in pins {
            let length = by + if *pin == "Split low" { 38.0 } else { 42.0 };
            let [got, _] = found[*pin];
            assert!((got - length * PI).abs() < 1e-6 * got, "{when}, {pin}: {} long, not {length}", got / PI);
        }
        assert!(!s.doc.to_json().contains("old_cap_names"), "{when}: every name is settled");
    };
    let all: (&[&str], &[&str]) = (&["Split", "Grooved"], &["Split up", "Split low", "Grooved up"]);
    // 4 lower, the slot from 40 up misses `Grooved`, and its cap has no faces of the slot around it.
    let split: (&[&str], &[&str]) = (&["Split"], &["Split up", "Split low"]);
    for (by, (posts, pins)) in [(4.0, all), (-4.0, split)] {
        for (file, posts_on) in [(&path, false), (&posts_off, true)] {
            for pins_first in [true, false] {
                let when = format!("by {by}, posts off {posts_on}, pins first {pins_first}");
                let mut s = Session::default();
                run(&mut s, "doc.open", json!({"path": file}));
                assert!(!s.document_differs() && s.undo.is_empty(), "{when}");
                let switch_on = |s: &mut Session| {
                    if posts_on {
                        on(s, &["Split", "Split slot", "Grooved", "Grooved slot"]);
                    }
                    on(s, pins);
                };
                if pins_first {
                    switch_on(&mut s);
                    check(&mut s, pins, 0.0, &when);
                    moved(&mut s, posts, by);
                } else {
                    moved(&mut s, posts, by);
                    switch_on(&mut s);
                }
                check(&mut s, pins, by, &when);
                // An undo step holds the names as they were: they are settled again.
                run(&mut s, "edit.undo", json!({}));
                run(&mut s, "edit.redo", json!({}));
                check(&mut s, pins, by, &format!("{when}, redone"));
            }
        }
    }
}

/// A hole through both lugs of a fork, cut by a pin that is kept: the hole's wall is two pieces, and
/// the pin's side has the same name. Offset Face on both pieces widens the hole in the fork alone,
/// as it does when the pin is not kept.
#[test]
fn offset_face_on_a_hole_through_two_lugs_works_beside_the_kept_tool() {
    let r = |radius: f64| 6720.0 - 16.0 * std::f64::consts::PI * radius * radius;
    for keep in [true, false] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "Fork"}));
        run(&mut s, "solid.box", json!({"corner": [-6, -11, 8], "length": 17, "width": 22, "height": 4, "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"base": [2, 0, 0], "radius": 5, "height": 20, "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.combine", json!({"target": "Fork", "tools": ["Pin"], "operation": "cut", "keep_tools": keep}));
        assert!((body_volume(&mut s, "Fork") - r(5.0)).abs() < 1e-6);
        run(&mut s, "solid.offset_face", json!({"body": "Fork", "faces": [[7, 0, 4], [7, 0, 16]], "distance": -0.2, "name": "Clearance"}));
        assert!((body_volume(&mut s, "Fork") - r(5.2)).abs() < 1e-6, "kept {keep}: {}", body_volume(&mut s, "Fork"));
        run(&mut s, "timeline.edit", json!({"feature": "Clearance", "set": {"distance": "-0.5"}}));
        assert!((body_volume(&mut s, "Fork") - r(5.5)).abs() < 1e-6, "kept {keep}, edited: {}", body_volume(&mut s, "Fork"));
        if keep {
            assert!((body_volume(&mut s, "Pin") - 500.0 * std::f64::consts::PI).abs() < 1e-6, "the pin stays as it is");
        }
    }
}

/// The same hole in a fork with a long tail: a slit between them is edited to go right through, the
/// tail keeps the name `Fork`, and both pieces of the wall are on the part that is split off. The
/// Offset Face made before the edit still widens the hole there.
#[test]
fn offset_face_on_a_hole_follows_its_wall_onto_a_part_that_is_split_off() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -10, 0], "length": 40, "width": 20, "height": 20, "operation": "new", "body_name": "Fork"}));
    run(&mut s, "solid.box", json!({"corner": [-6, -11, 8], "length": 17, "width": 22, "height": 4, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [2, 0, 0], "radius": 5, "height": 20, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-8, -11, 1], "length": 1, "width": 22, "height": 30, "operation": "cut", "name": "Slit"}));
    run(&mut s, "solid.offset_face", json!({"body": "Fork", "faces": [[7, 0, 4], [7, 0, 16]], "distance": -0.2}));
    run(&mut s, "timeline.edit", json!({"feature": "Slit", "set": {"corner": [-8, -11, -1]}}));
    s.refresh();
    assert_eq!(failures(&s), Vec::<String>::new());
    let holed = 5520.0 - 16.0 * std::f64::consts::PI * 5.2 * 5.2;
    assert!((body_volume(&mut s, "Fork") - 8800.0).abs() < 1e-6, "the tail stays as it is");
    let total = total_volume(&mut s);
    assert!((total - 8800.0 - holed).abs() < 1e-6, "{total}");
}

/// A pocket cut by a block that is kept, with a ring groove round the middle of its floor: the
/// island inside the groove keeps the floor's own name. Offset Face on the island lowers it alone,
/// not the floor outside the groove.
#[test]
fn offset_face_on_an_island_in_a_pocket_leaves_the_floor_round_it_beside_the_kept_tool() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 10], "length": 40, "width": 40, "height": 10, "operation": "new", "body_name": "Tool"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Tool"], "operation": "cut", "keep_tools": true}));
    run(&mut s, "solid.torus", json!({"center": [0, 0, 10], "major": 10, "minor": 2, "operation": "cut", "into": "Block"}));
    let before = body_volume(&mut s, "Block");
    run(&mut s, "solid.offset_face", json!({"body": "Block", "faces": [[1, 1, 10]], "distance": -1}));
    // The island's top disc, r 8, goes down 1 mm, out to the groove's wall: r(z) = 10 - sqrt(4 - z^2).
    let taken = before - body_volume(&mut s, "Block");
    let root = std::f64::consts::PI / 3.0 + 3f64.sqrt() / 2.0;
    let by_hand = std::f64::consts::PI * (100.0 - 20.0 * root + 4.0 - 1.0 / 3.0);
    assert!((taken - by_hand).abs() < 1e-3, "{taken}, by hand {by_hand}");
}
