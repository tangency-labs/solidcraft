//! The Convert Mesh button on a tool's refusal of a mesh body (#36320).

use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_kernel::api::Vec3;

use super::*;
use crate::dialogs::Kind;
use crate::preselect_tests::mesh_conversion_harness;
use crate::scenario::{self, Harness};

const IN_WINDOW: &str = "dialog:convert_mesh";
const IN_TOAST: &str = "toast:convert_mesh";
const NEEDS_SOLID: &str = "Mesh is a mesh body, and a cut needs a solid: use Convert Mesh to make it a solid first";

/// Convert Mesh is open, with `body` picked.
fn converts(h: &Harness, body: &str) -> bool {
    h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::MeshConvert { .. }) && d.inputs[0].items == [Sel::Body { name: body.into() }])
}

/// Transform Face with the mesh body's face picked and OK pressed: it refuses the body.
fn refused_transform(h: &mut Harness) {
    h.app.home.open = false;
    h.app.session.selection = vec![Sel::Face { body: "Mesh".into(), index: 0, point: Vec3::new(5.0, 10.0, 30.0) }];
    h.app.start("solid.transform_face");
    h.frames(3);
    crate::dialogs::confirm(&mut h.app);
    h.frames(3);
}

/// Frames until the tool's refusal, which a worker can bring, stands in its window with the button.
/// The deadline only reports one that never comes.
fn until_offered(h: &mut Harness, what: &str) {
    let stuck = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while scenario::handle_at(IN_WINDOW).is_none() {
        let said = h.app.dialog.as_ref().map(|d| d.error.clone());
        assert!(std::time::Instant::now() < stuck, "{what}: {said:?}, {:?}", h.app.preview.error);
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The window scrolls a new refusal into view.
    h.frames(30);
}

/// The engine's refusals name the body bare, quoted, or as the owner of a picked face, and the
/// STEP export says what it is in other words. All of them are about that body, and no other.
#[test]
fn a_refusal_is_about_the_mesh_body_it_names() {
    for text in [
        NEEDS_SOLID,
        "no face at [5, 10, 30]: `Mesh` is a mesh body, which has no faces; use Convert Mesh to make it a solid first",
        "`Mesh` is a mesh body and has no exact planar faces; convert it to a solid with Convert Mesh (`mesh.convert`) first",
        "`Face3` is a face of mesh body `Mesh` (a mesh, not a solid): use Convert Mesh to make it a solid first",
        "STEP export writes solids and surfaces, and `Mesh` is a mesh: convert it to a solid with Convert Mesh first, or export it as STL",
        "Mesh is a mesh body: tab and slot needs a solid",
    ] {
        assert!(refuses(text, "Mesh"), "{text}");
        assert!(!refuses(text, "Block"), "{text}");
    }
    for text in ["`Mesh` is not a mesh body", "Mesh: skipped: a mesh body is not written to STEP", "pick a face of Mesh"] {
        assert!(!refuses(text, "Mesh"), "{text}");
    }
}

/// The tool's window offers Convert Mesh under its refusal, whether that names the body (Offset
/// Face, Transform Face, which words it in the interface language) or not (Shell, Thicken,
/// Convert to Sheet Metal). A click closes the tool, opens Convert Mesh with the refused body
/// picked, and changes nothing in the design.
#[test]
fn a_tool_that_refuses_a_mesh_offers_to_convert_it() {
    let face = Sel::Face { body: "Mesh".into(), index: 0, point: Vec3::new(5.0, 10.0, 30.0) };
    let body = Sel::Body { name: "Mesh".into() };
    for (command, pick) in
        [("solid.offset_face", &face), ("solid.transform_face", &face), ("solid.shell", &body), ("surface.thicken", &body), ("sheet.convert", &body)]
    {
        for language in ["en", "de"] {
            let mut h = mesh_conversion_harness();
            h.app.home.open = false;
            h.app.preferences.language = language.into();
            h.app.session.selection = vec![pick.clone()];
            h.app.start(command);
            h.frames(3);
            crate::dialogs::confirm(&mut h.app);
            let before = h.app.session.doc.to_json();
            until_offered(&mut h, &format!("{command} in {language}"));
            h.step(&json!({"click": {"handle": IN_WINDOW}})).unwrap();
            h.frames(3);
            assert!(converts(&h, "Mesh"), "{command} in {language}");
            assert_eq!(h.app.session.doc.to_json(), before, "{command} in {language}: nothing is converted before OK");
        }
    }
}

/// A refusal of a solid has no such button, and neither has one that comes while its feature is
/// edited: the feature stays before a conversion made now.
#[test]
fn only_a_mesh_is_offered_to_be_converted() {
    let mut h = mesh_conversion_harness();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Solid"})).unwrap();
    refused_transform(&mut h);
    let d = h.app.dialog.as_mut().unwrap();
    d.error = Some("Solid can't be changed".into());
    h.frames(3);
    assert!(scenario::handle_at("dialog:create_issue").is_some(), "the refusal shows");
    assert!(scenario::handle_at(IN_WINDOW).is_none());
    let d = h.app.dialog.as_mut().unwrap();
    d.error = Some(NEEDS_SOLID.into());
    h.frames(3);
    assert!(scenario::handle_at(IN_WINDOW).is_some());
}

/// The toast of a refusal outside a tool's window (a STEP export of the mesh) offers it as well.
#[test]
fn the_toast_of_a_refused_mesh_offers_to_convert_it() {
    let mut h = mesh_conversion_harness();
    h.app.home.open = false;
    let path = h.dir.join("mesh.step");
    let refused = h.app.run("file.export", json!({"path": path.to_string_lossy()})).unwrap_err();
    h.app.set_command_error("file.export", &refused);
    h.frames(3);
    assert!(scenario::handle_at(IN_TOAST).is_some(), "{refused}");
    h.step(&json!({"click": {"handle": IN_TOAST}})).unwrap();
    h.frames(3);
    assert!(converts(&h, "Mesh"));
    assert!(h.app.status.as_ref().is_none_or(|(text, ..)| !text.contains("is a mesh")), "the refusal goes: {:?}", h.app.status);
}

/// The engine's refusal reads in the interface language, and the toast offers Convert Mesh in every
/// one of them: it takes the body from the engine's own words, not from the translated ones.
#[test]
fn the_toast_offers_to_convert_a_refused_mesh_in_every_language() {
    for operation in ["cut", "intersect"] {
        for language in ["en", "de", "fr", "ja", "ar"] {
            let mut h = mesh_conversion_harness();
            h.app.home.open = false;
            h.app.preferences.language = language.into();
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Solid"})).unwrap();
            let refused = h.app.run("solid.combine", json!({"target": "Mesh", "tools": ["Solid"], "operation": operation}));
            let english = refused.clone().unwrap_err();
            assert!(english.contains("Mesh is a mesh body"), "{english}");
            h.app.finish_command("solid.combine", &refused);
            h.frames(3);
            let (said, ..) = h.app.status.clone().unwrap();
            assert_eq!(said.contains("is a mesh body"), language == "en", "{language}: {said}");
            assert!(scenario::handle_at(IN_TOAST).is_some(), "{operation} in {language}: {said}");
            h.step(&json!({"click": {"handle": IN_TOAST}})).unwrap();
            h.frames(3);
            assert!(converts(&h, "Mesh"), "{operation} in {language}");
        }
    }
}

/// The toast is about one body of one design: the button goes once that body is a solid, while
/// another design is in front, and with the next message.
#[test]
fn the_toast_stops_offering_what_no_longer_applies() {
    let refused = || {
        let mut h = mesh_conversion_harness();
        h.app.home.open = false;
        h.app.set_status(NEEDS_SOLID, true);
        h.frames(3);
        assert_eq!(h.app.offers_convert_mesh(), Some("Mesh"));
        assert!(scenario::handle_at(IN_TOAST).is_some());
        h
    };
    let mut h = refused();
    h.app.run("mesh.convert", json!({"body": "Mesh"})).unwrap();
    h.app.set_status(NEEDS_SOLID, true);
    assert_eq!(h.app.offers_convert_mesh(), None, "it is a solid now");

    let mut h = refused();
    h.app.session = solidcraft_engine_app::session_new(h.app.session.doc.as_ref().clone());
    assert_eq!(h.app.offers_convert_mesh(), None, "another design is in front");

    let mut h = refused();
    h.app.set_status("Saved", false);
    h.frames(3);
    assert_eq!(h.app.offers_convert_mesh(), None);
    assert!(scenario::handle_at(IN_TOAST).is_none());
}

/// Convert Mesh is not offered where it can't help: on a locked body, or while a sketch is edited,
/// which stays before the conversion.
#[test]
fn a_mesh_that_cannot_be_converted_now_is_not_offered() {
    let mut h = mesh_conversion_harness();
    assert_eq!(refused(&h.app, NEEDS_SOLID).as_deref(), Some("Mesh"));
    h.app.session.visibility.locked_bodies.push("Mesh".into());
    assert_eq!(refused(&h.app, NEEDS_SOLID), None, "locked");
    h.app.session.visibility.locked_bodies.clear();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert_eq!(refused(&h.app, NEEDS_SOLID), None, "in a sketch");
}

/// A body whose name ends like another's: the longer name is the one the refusal means.
#[test]
fn the_longest_name_a_refusal_ends_with_is_meant() {
    let mut h = mesh_conversion_harness();
    let path = h.dir.join("Big Mesh.obj");
    std::fs::write(&path, "o Big Mesh\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n").unwrap();
    h.app.run("file.insert_mesh", json!({"path": path.to_string_lossy()})).unwrap();
    let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let big = names.iter().find(|n| n.ends_with(" Mesh")).unwrap_or_else(|| panic!("{names:?}")).clone();
    assert_eq!(refused(&h.app, &format!("{big} is a mesh body, and a cut needs a solid")), Some(big));
    assert_eq!(refused(&h.app, NEEDS_SOLID).as_deref(), Some("Mesh"));
}
