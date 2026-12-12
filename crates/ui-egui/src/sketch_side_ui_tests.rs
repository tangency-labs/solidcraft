//! Sketch on an origin plane from either side: the new sketch faces the viewer and the view
//! turns to it from where it was, never round to the far side (#1586).

use crate::scenario::Harness;
use cad_values::{Plane, Vec3};
use serde_json::json;
use solidcraft_engine::doc::{FeatureKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

#[test]
fn create_sketch_exposes_its_plane_offset() {
    let mut h = Harness::new();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.frames(3);
    capture_creation_dialog(&mut h, "create-sketch");
    assert!(crate::scenario::rect_of("dialog:widget:Offset").is_some(), "Create Sketch draws its Offset field before the plane is picked");
}

#[test]
fn create_sketch_offset_can_be_typed_and_cancelled() {
    let mut h = Harness::new();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Offset"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"10 mm"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().extra["offset"], "10 mm");
    capture_creation_dialog(&mut h, "offset-entered");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before, "cancelling the offset does not make a sketch");
}

fn capture_creation_dialog(h: &mut Harness, stage: &str) {
    let Ok(dir) = std::env::var("SOLIDCRAFT_SKETCH_OFFSET_EVIDENCE") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    for (width, height) in [(1280.0, 720.0), (900.0, 600.0)] {
        h.ctx = crate::fonts::test_context();
        h.ctx.enable_accesskit();
        solidcraft_theme::apply(&h.ctx);
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        let mut textures = std::collections::HashMap::new();
        let mut output = egui::FullOutput::default();
        for _ in 0..8 {
            output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), focused: true, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            });
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
        }
        crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures)
            .save(std::path::Path::new(&dir).join(format!("{stage}-{width:.0}x{height:.0}.png")))
            .unwrap();
    }
}

#[test]
fn create_sketch_uses_signed_offsets_in_the_designs_units() {
    for (units, text, expected_y) in [("mm", "10", 10.0), ("mm", "-4 mm", -4.0), ("in", "2", 50.8)] {
        let mut h = Harness::new();
        h.app.preferences.look_at_anim = false;
        h.app.session.doc_mut().units = units.into();
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.app.dialog.as_mut().unwrap().extra.insert("offset".into(), json!(text));
        h.step(&json!({"click":{"plane":"XZ"}})).unwrap();
        h.settle();
        let world = h.app.session.world_state().unwrap();
        let plane = world.sketches.first().expect("a sketch on the selected plane").plane;
        assert!((plane.origin.y - expected_y).abs() < 1e-9, "{units}, {text}: expected y={expected_y}, got {:?}", plane.origin);
        if units == "mm" && text == "10" && std::env::var_os("SOLIDCRAFT_SKETCH_OFFSET_EVIDENCE").is_some() {
            h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,5]})).unwrap();
            h.frames(3);
            capture_creation_dialog(&mut h, "sketch-result");
        }
    }
}

#[test]
fn create_sketch_keeps_a_driving_offset_expression() {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    h.app.run("parameters.add", json!({"name":"height","expression":"20 mm"})).unwrap();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("offset".into(), json!("height / 2"));
    h.step(&json!({"click":{"plane":"XY"}})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let z = |h: &Harness| h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane.origin.z;
    assert!((z(&h) - 10.0).abs() < 1e-9);
    h.app.run("parameters.change", json!({"name":"height","expression":"30 mm"})).unwrap();
    assert!((z(&h) - 15.0).abs() < 1e-9, "the offset follows its parameter");
}

#[test]
fn create_sketch_refuses_an_invalid_offset_without_making_a_sketch() {
    let mut h = Harness::new();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("offset".into(), json!("not_a_length"));
    h.step(&json!({"click":{"plane":"XY"}})).unwrap();
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.dialog.as_ref().unwrap().error.is_some());
    h.step(&json!({"click":{"handle":"dialog:Offset"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"1"})).unwrap();
    h.frames(2);
    assert!(h.app.session.active_sketch.is_none(), "a valid prefix must not create the sketch while its offset is being typed");
    h.step(&json!({"text":"2 mm"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    let sketch = h.app.session.active_sketch.expect("Enter retries the picked plane with the corrected offset");
    assert!((h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane.origin.z - 12.0).abs() < 1e-9);
}

fn sketch_from(yaw: f64, pitch: f64, name: &str) -> (Harness, Vec3, Plane) {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    h.app.cam.yaw = yaw;
    h.app.cam.pitch = pitch;
    let eye = h.app.cam.eye();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.step(&json!({"click":{"plane":name}})).unwrap();
    h.settle();
    let plane = h.app.session.world_state().unwrap().sketches.first().map(|s| s.plane).expect("a sketch on the plane");
    (h, eye, plane)
}

#[test]
fn a_new_sketch_on_an_origin_plane_faces_the_side_it_was_started_from() {
    // (yaw, pitch, plane, the plane's own normal); each plane from both of its sides.
    let cases = [
        (0.4, 0.4, "XZ", Vec3::Y),
        (std::f64::consts::PI - 0.4, 0.4, "XZ", Vec3::Y),
        (-1.2, 0.4, "YZ", Vec3::X),
        (1.2, 0.4, "YZ", Vec3::X),
        (-0.6, 0.5, "XY", Vec3::Z),
        (-0.6, -0.5, "XY", Vec3::Z),
    ];
    for (yaw, pitch, name, own) in cases {
        let (h, eye, plane) = sketch_from(yaw, pitch, name);
        let n = plane.normal();
        let what = format!("{name} from yaw {yaw} pitch {pitch}");
        assert!(n.dot(own).abs() > 0.999, "{what}: sketched on {n:?}");
        assert!(eye.dot(n) > 0.0, "{what}: the sketch normal {n:?} points away from the eye {eye:?}");
        // The view looks straight at the sketch from the side it was looking from.
        let after = h.app.cam.eye();
        assert!(after.dot(own * eye.dot(own).signum()) > 0.0, "{what}: the view turned to the far side {after:?}");
        let (right, up, back) = h.app.cam.basis();
        assert!(back.dot(n) > 0.999, "{what}: not looking straight at the sketch ({back:?})");
        // Only a sketch from behind the plane saves the flip, turned so its x runs right and
        // its y up on screen (a plane's own side keeps its own axes, as before).
        let sketch = h.app.session.active_sketch.unwrap();
        let FeatureKind::Sketch { plane: saved, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else { panic!() };
        let behind = eye.dot(own) < 0.0;
        if behind {
            assert!(right.dot(plane.x) > 0.999 && up.dot(plane.y) > 0.999, "{what}: sketch axes {:?} {:?} on screen", plane.x, plane.y);
        }
        assert_eq!(matches!(saved, PlaneRef::Flipped { .. }), behind, "{what}: saved {saved:?}");
    }
}

#[test]
fn a_flipped_sketch_extrudes_toward_the_viewer_and_reopens_the_same() {
    let (mut h, _, plane) = sketch_from(0.4, 0.4, "XZ");
    assert!(plane.normal().dot(Vec3::Y) < -0.999);
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,5]})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"sketch":sketch,"distance":4,"operation":"new_body","body_name":"Block"})).unwrap();
    let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Block").map(|b| b.mesh().bounds()).expect("an extruded body");
    let before = bounds(&h);
    assert!(before.min.y < -3.9 && before.max.y < 1e-6, "extruded away from the viewer: {before:?}");
    let path = h.dir.join("flipped-sketch.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    assert_eq!(bounds(&h), before);
}

#[test]
fn a_construction_plane_seen_from_below_gets_a_sketch_facing_down() {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"5 mm","name":"P"})).unwrap();
    h.app.cam.yaw = -0.6;
    h.app.cam.pitch = -0.5;
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "P".into(), feature: None }];
    h.step(&json!({"key":"L"})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.expect("a sketch on P");
    let plane = h.app.session.world_state().unwrap().sketch(sketch).map(|s| s.plane).unwrap();
    assert!(plane.normal().z < -0.999 && (plane.origin.z - 5.0).abs() < 1e-9, "{plane:?}");
    assert!(h.app.cam.eye().z < 5.0, "the view stays below the plane");
}
