//! The Image Relief handles: the marker drags the image's centre across the model, the grip
//! turns the image as Angle.

use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::dialogs::Kind;
use crate::scenario::Harness;

/// A PNG image of one level all over.
fn even(w: u32, h: u32, level: u8) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(w, h, image::Luma([level]))).write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

/// An 80 × 50 × 10 plate seen from the top, with the handles on, and the Image Relief dialog
/// open on its top at (20, 15) with a white image 16 × 8 pixels.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.home.open = false;
    h.app.preferences.placement_handles = true;
    h.app.run("solid.box", json!({"length": 80, "width": 50, "height": 10, "body_name": "Plate"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let path = crate::scenario::image_file(&even(16, 8, 255));
    h.app.start("mesh.image_relief");
    h.frames(3);
    let point = Vec3::new(20.0, 15.0, 10.0);
    let index = crate::open_meshing::session_world(&h.app.session).body("Plate").unwrap().body.face_at_point(point).unwrap().unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Face { body: "Plate".into(), index, point }];
    let Kind::ImageRelief { image, width, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *image = path;
    *width = "20 mm".into();
    h.settle();
    h
}

fn centre(h: &Harness) -> Vec3 {
    match h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()) {
        Some(Sel::Face { point, .. }) => *point,
        other => panic!("the Face input holds the image's centre, not {other:?}"),
    }
}

fn angle(h: &Harness) -> String {
    match &h.app.dialog.as_ref().expect("a dialog is open").kind {
        Kind::ImageRelief { angle, .. } => angle.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_marker_moves_the_image_and_the_grip_turns_it() {
    let mut h = plate();
    assert!(h.at(&json!({"handle": "relief:position"})).is_ok(), "the marker is published");
    h.step(&json!({"drag": [{"handle": "relief:position"}, {"world": [50, 30, 10]}], "steps": 12})).unwrap();
    h.settle();
    assert!(centre(&h).dist(Vec3::new(50.0, 30.0, 10.0)) < 0.5, "dragged across the face: {:?}", centre(&h));

    // A quarter turn of the grip about the marker on screen: the top view looks straight down
    // on the face, so the image turns a quarter, one way or the other as the screen's y runs.
    let ball = h.at(&json!({"handle": "relief:position"})).unwrap();
    let grip = h.at(&json!({"handle": "relief:rotate"})).unwrap();
    let (dx, dy) = (grip[0] - ball[0], grip[1] - ball[1]);
    assert!(dx.det_hypot(dy) > 20.0, "the grip stands off the marker: {grip:?} {ball:?}");
    h.step(&json!({"drag": [grip, [ball[0] - dy, ball[1] + dx]], "steps": 16})).unwrap();
    h.settle();
    assert!(["90 deg", "-90 deg", "270 deg"].contains(&angle(&h).as_str()), "turned a quarter: {}", angle(&h));
}

/// A new relief hides its body on OK. Edited, its marker still drags across that body, which stays
/// hidden in the design.
#[test]
fn the_marker_moves_an_edited_image_across_the_body_it_hid() {
    let mut h = plate();
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none() && !h.app.session.body_visible("Plate"), "made, and its body hidden");
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.settle();
    h.step(&json!({"drag": [{"handle": "relief:position"}, {"world": [50, 30, 10]}], "steps": 12})).unwrap();
    h.settle();
    assert!(centre(&h).dist(Vec3::new(50.0, 30.0, 10.0)) < 0.5, "dragged across the face: {:?}", centre(&h));
    assert!(!h.app.session.body_visible("Plate"));
}

/// Another image saved under the same name while the dialog is open: the outline takes its shape
/// and the preview its level. White 16 × 8 pixels at 20 mm wide is 10 mm high and rises 1 mm above
/// the plate's 10; a grey of 51 in 255, 16 × 32, is 40 mm high and rises a fifth of that.
#[test]
fn an_image_changed_under_the_same_name_shows_at_once() {
    let mut h = plate();
    h.frames_after_preview(4);
    let seen = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        (super::size(&h.app, d).unwrap(), h.app.preview.bounds.max.z)
    };
    let (size, top) = seen(&h);
    assert!(size == (20.0, 10.0) && (top - 11.0).abs() < 1e-6, "{size:?} {top}");
    let Kind::ImageRelief { image, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
    std::fs::write(image, even(16, 32, 51)).unwrap();
    h.frames_after_preview(4);
    let (size, top) = seen(&h);
    assert!(size == (20.0, 40.0) && (top - 10.2).abs() < 1e-6, "{size:?} {top}");
}
