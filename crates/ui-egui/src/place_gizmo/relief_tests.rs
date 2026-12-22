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
    let Kind::ImageRelief { image, width, mesh: as_mesh, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *image = path;
    *as_mesh = true;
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

/// A click on a face puts the image at its middle, wherever the face was clicked: the top of an
/// 80 × 50 plate has it at (40, 25). Another click on the same face moves the image there. So does a
/// face selected before the tool starts. A ring's middle is in its hole, so the click places it.
#[test]
fn a_picked_face_takes_the_image_at_its_middle_and_a_second_click_moves_it() {
    let mut h = plate();
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    let near = |h: &Harness, x: f64, y: f64, within: f64| centre(h).dist(Vec3::new(x, y, 10.0)) < within;
    let click = |h: &mut Harness, at: [f64; 3]| {
        h.step(&json!({"click": {"world": at}})).unwrap();
        h.settle();
    };
    h.app.start("mesh.image_relief");
    h.frames(3);
    click(&mut h, [8.0, 40.0, 10.0]);
    assert!(near(&h, 40.0, 25.0, 1e-6), "{:?}", centre(&h));
    click(&mut h, [12.0, 12.0, 10.0]);
    assert!(near(&h, 12.0, 12.0, 0.5), "{:?}", centre(&h));
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();

    let point = Vec3::new(5.0, 5.0, 10.0);
    let index = crate::open_meshing::session_world(&h.app.session).body("Plate").unwrap().body.face_at_point(point).unwrap().unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index, point }];
    h.app.start("mesh.image_relief");
    h.frames(3);
    assert!(near(&h, 40.0, 25.0, 1e-6), "selected first: {:?}", centre(&h));
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();

    h.app.run("solid.cylinder", json!({"base": [40, 25, -1], "radius": 10, "height": 12, "operation": "cut"})).unwrap();
    h.settle();
    h.app.session.selection.clear();
    h.app.start("mesh.image_relief");
    h.frames(3);
    click(&mut h, [10.0, 40.0, 10.0]);
    assert!(near(&h, 10.0, 40.0, 0.5), "the middle is in the hole: {:?}", centre(&h));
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
    // A file of its own: the one `plate` picks is shared with every test that uses that picture.
    let own = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-relief-changed-{}.png", std::process::id()));
    std::fs::write(&own, even(16, 8, 255)).unwrap();
    if let Kind::ImageRelief { image, mesh: as_mesh, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *image = own.to_str().unwrap().into();
        *as_mesh = true;
    }
    h.frames_after_preview(4);
    let seen = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        (super::size(&h.app, d).unwrap(), h.app.preview.bounds.max.z)
    };
    let (size, top) = seen(&h);
    assert!(size == (20.0, 10.0) && (top - 11.0).abs() < 1e-6, "{size:?} {top}");
    std::fs::write(&own, even(16, 32, 51)).unwrap();
    h.frames_after_preview(4);
    let (size, top) = seen(&h);
    let _ = std::fs::remove_file(&own);
    assert!(size == (20.0, 40.0) && (top - 10.2).abs() < 1e-6, "{size:?} {top}");
}

/// With Sketch line active, a click on a straight line of a sketch takes it and one on a circle
/// takes nothing; a face click before that leaves Face active. The line gives the image's
/// width, so the Width field is off and the handles are gone, and the command gets the line. Made
/// and edited, the dialog shows the line again, and clearing it brings the handles back.
#[test]
fn a_sketch_line_places_the_image_instead_of_the_handles() {
    let mut h = plate();
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 10, "name": "Place", "project_edges": false})).unwrap();
    h.app.run("sketch.line", json!({"points": [[45, 30], [65, 30]], "ids": ["across"]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [20, 35], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Place").unwrap().id;
    let path = crate::scenario::image_file(&even(16, 8, 255));
    h.app.start("mesh.image_relief");
    h.frames(3);
    if let Kind::ImageRelief { image, mesh: as_mesh, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *image = path;
        *as_mesh = true;
    }
    let click = |h: &mut Harness, at: [f64; 3]| {
        h.step(&json!({"click": {"world": at}})).unwrap();
        h.settle();
    };
    let line = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
    click(&mut h, [12.0, 15.0, 10.0]);
    assert!(centre(&h).dist(Vec3::new(40.0, 25.0, 10.0)) < 1e-6, "a face click centres the image: {:?}", centre(&h));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the line is optional, so Face stays the input picked into");
    assert!(h.at(&json!({"handle": "relief:position"})).is_ok());
    h.app.dialog.as_mut().unwrap().active = 1;
    click(&mut h, [25.0, 35.0, 10.0]);
    assert_eq!(line(&h), [], "a circle places nothing");
    click(&mut h, [55.0, 30.0, 10.0]);
    let across = Sel::ExternalSketchCurve { sketch, id: "across".into() };
    assert_eq!(line(&h), std::slice::from_ref(&across));
    let shown = |h: &mut Harness| h.at(&json!({"handle": "relief:position"})).is_ok() || h.at(&json!({"handle": "relief:rotate"})).is_ok();
    assert!(!shown(&mut h), "the sketch moves the image, not the handles");
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((&commands[0].1["sketch"], &commands[0].1["line"]), (&json!(sketch), &json!("across")));
    // The line gives the width: what is left in the field it turns off does not stop the relief.
    let width = |h: &mut Harness, text: &str| {
        let Kind::ImageRelief { width, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
        *width = text.into();
        crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["width"].clone()
    };
    assert_eq!(width(&mut h, "12 mm"), json!("12 mm"));
    assert_eq!(width(&mut h, "no such"), json!("30 mm"));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "made");
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.settle();
    assert_eq!(line(&h), [across], "the edit shows the line");
    assert!(!shown(&mut h));
    h.app.dialog.as_mut().unwrap().inputs[1].items.clear();
    h.settle();
    assert!(shown(&mut h), "without the line the handles are back");
}

/// A black image raises nothing of a mesh body, which takes the relief itself: the body stays shown
/// in the preview. A solid is hidden behind the relief made beside it whatever the image.
#[test]
fn a_mesh_body_a_black_image_leaves_alone_stays_shown() {
    for mesh in [false, true] {
        let mut h = plate();
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        let body = if mesh {
            // An earlier relief's, beside the place taken below.
            let white = crate::scenario::image_file(&even(16, 8, 255));
            h.app.run("mesh.image_relief", json!({"face": [60, 35, 10], "body": "Plate", "mode": "mesh", "path": white, "width": 10})).unwrap();
            h.app.session.model.state().bodies.last().unwrap().name.clone()
        } else {
            "Plate".to_owned()
        };
        h.settle();
        let path = crate::scenario::image_file(&even(16, 8, 0));
        h.app.start("mesh.image_relief");
        h.frames(3);
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Face { body: body.clone(), index: 0, point: Vec3::new(20.0, 15.0, 10.0) }];
        let Kind::ImageRelief { image, mesh: as_mesh, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *image = path;
        *as_mesh = true;
        h.frames_after_preview(4);
        assert!(h.app.preview.active, "previewed (mesh: {mesh})");
        assert_eq!(h.app.preview.replaced.contains(&body), !mesh, "mesh: {mesh}");
    }
}
