//! Extrude's automatic To Object: with profiles picked, a pick off their plane is the object to
//! extrude to, and the extent turns to To Object without the Extent Type choice.
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::{Dialog, Kind, apply_commands, face_sel};
use crate::scenario::Harness;
use crate::selection::SelectionExt;
use crate::viewport::Hit;

/// A 10 x 10 profile on XY, a 20 mm box beside it (x 30..50), a cylinder further on (x 65..75)
/// and construction planes 25 mm above and 12.345678 mm below XY; the Extrude dialog open with
/// the profile picked and the automatic To Object preference on.
fn scene() -> Harness {
    scene_with(true)
}

fn scene_with(auto_to_object: bool) -> Harness {
    scene_after(auto_to_object, |_| {})
}

/// [`scene_with`], with `more` run on the model before the dialog opens.
fn scene_after(auto_to_object: bool, more: impl FnOnce(&mut Harness)) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.extrude_auto_to_object = auto_to_object;
    more(&mut h);
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 0, 0]})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 30, "base": [70, 10, 0], "operation": "new_body"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Lid"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": -12.345678, "name": "Under"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.active = 0;
    // Extrude decides its operation off the window thread after the profile is picked; Join
    // shows Target Bodies and New does not, so the form has its final rows only then (#17657).
    for _ in 0..500 {
        h.frames(1);
        if !h.app.dialog.as_ref().is_some_and(|d| d.op_auto.pending) {
            break;
        }
    }
    h.frames(2);
    h
}

fn dialog(h: &Harness) -> &Dialog {
    h.app.dialog.as_ref().unwrap()
}

/// A click on `hit` as the viewport makes it: the dialog's candidate, then its pick.
fn click(h: &mut Harness, hit: impl FnOnce(&Harness) -> Hit) -> bool {
    let hit = hit(h);
    let mut d = h.app.dialog.take().unwrap();
    let sel = d.candidate(&h.app.session, &hit);
    if let Some(sel) = sel.clone() {
        d.pick(&h.app.session, sel);
    }
    h.app.dialog = Some(d);
    h.frames(2);
    sel.is_some()
}

fn face_hit(h: &Harness, p: Vec3) -> Hit {
    let Some(Sel::Face { body, index, point }) = face_sel(&h.app.session, p) else { panic!("no face at {p:?}") };
    Hit::Face { body, index, point }
}

fn to_object(d: &Dialog) -> Option<&Sel> {
    d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first())
}

fn distance(d: &Dialog) -> String {
    let Kind::Extrude { distance, .. } = &d.kind else { panic!("extrude") };
    distance.clone()
}

#[test]
fn face_off_the_profile_plane_turns_the_extent_to_that_face() {
    let mut h = scene();
    assert!(to_object(dialog(&h)).is_none(), "Distance first");
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
    let d = dialog(&h);
    assert!(matches!(to_object(d), Some(Sel::Face { .. })));
    assert_eq!(d.inputs[0].items.len(), 1, "the profile stays the only profile");
    assert_eq!(d.active, 1, "the To Object input is active");
    assert_eq!(distance(d), "20 mm", "the length is the target's");
    let commands = apply_commands(&h.app, d).unwrap();
    let params = &commands[0].1;
    assert!(params.get("to").is_some());
    let reach = solidcraft_engine::extrude_reach(&h.app.session, params).unwrap();
    assert!((reach - 20.0).abs() < 1e-9, "{reach}");
    // OK builds the extrude up to the face.
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    let state = crate::open_meshing::session_world(&h.app.session);
    let volume: f64 = state.bodies.iter().filter_map(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume).sum();
    // The box, the cylinder and the 10 x 10 x 20 extrude.
    let expected = 8000.0 + std::f64::consts::PI * 25.0 * 30.0 + 2000.0;
    assert!((volume - expected).abs() < 1.0, "{volume}");
}

#[test]
fn the_length_to_the_object_is_in_the_designs_unit() {
    let mut h = scene();
    // The scene's numbers are millimetres, so the unit changes once it is built.
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.frames(2);
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
    assert!(to_object(dialog(&h)).is_some());
    assert_eq!(distance(dialog(&h)), "0.787401574803 in");
}

#[test]
fn coplanar_face_stays_a_profile() {
    let mut h = scene();
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 0.0))));
    let d = dialog(&h);
    assert!(to_object(d).is_none());
    assert_eq!(d.inputs[0].items.len(), 2, "the bottom face joins the profiles");
    assert_eq!(distance(d), "10 mm");
}

#[test]
fn vertex_and_curved_face_are_targets() {
    let mut h = scene();
    // A vertex in the profile plane is not something to go to.
    assert!(!click(&mut h, |h| Hit::Vertex { body: dialog_body(h), point: Vec3::new(50.0, 20.0, 0.0) }));
    assert!(to_object(dialog(&h)).is_none());
    assert!(click(&mut h, |h| Hit::Vertex { body: dialog_body(h), point: Vec3::new(50.0, 20.0, 20.0) }));
    assert!(matches!(to_object(dialog(&h)), Some(Sel::Vertex { .. })));

    let mut h = scene();
    assert!(click(&mut h, curved_hit));
    assert!(matches!(to_object(dialog(&h)), Some(Sel::Face { .. })));
}

/// The cylinder's side, at the middle of one of its triangles.
fn curved_hit(h: &Harness) -> Hit {
    let st = crate::open_meshing::session_world(&h.app.session);
    for b in &st.bodies {
        let m = b.mesh();
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([p, q, r]) = m.tri(t) else { continue };
            if b.body.planar_face(*f as usize).is_none() {
                return Hit::Face { body: b.name.clone(), index: *f as usize, point: (p + q + r) * (1.0 / 3.0) };
            }
        }
    }
    panic!("no curved face")
}

fn dialog_body(h: &Harness) -> String {
    crate::open_meshing::session_world(&h.app.session).bodies.first().unwrap().name.clone()
}

#[test]
fn parallel_construction_plane_is_a_target_and_a_crossing_one_is_not() {
    let mut h = scene();
    assert!(!click(&mut h, |_| Hit::Plane { name: "YZ".into(), point: Vec3::new(0.0, 5.0, 5.0), feature: None }));
    assert!(to_object(dialog(&h)).is_none());
    // As the view picks it: with its feature id (#28984).
    let lid = h.app.session.doc.find_feature("Lid").unwrap().id;
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: Some(lid) }));
    let d = dialog(&h);
    // The plane itself, so the extrude follows it when it moves (#8527).
    assert_eq!(to_object(d), Some(&Sel::Plane { name: "Lid".into(), feature: Some(lid) }));
    assert_eq!(distance(d), "25 mm");
    // The profile plane itself is nowhere to go: the target stays.
    assert!(!click(&mut h, |_| Hit::Plane { name: "XY".into(), point: Vec3::new(5.0, 5.0, 0.0), feature: None }));
    assert_eq!(to_object(dialog(&h)), Some(&Sel::Plane { name: "Lid".into(), feature: Some(lid) }));
}

#[test]
fn without_profiles_a_face_is_a_profile() {
    let mut h = scene();
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
    let d = dialog(&h);
    assert!(to_object(d).is_none());
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { .. }]));
}

#[test]
fn thin_extrude_keeps_its_picks() {
    let mut h = scene();
    if let Some(Kind::Extrude { thin, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *thin = true;
    }
    click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0)));
    assert!(to_object(dialog(&h)).is_none());
}

#[test]
fn target_below_keeps_its_side_and_exact_length() {
    let mut h = scene();
    // As the browser picks a plane: no place on it.
    assert!(click(&mut h, |_| Hit::Plane { name: "Under".into(), point: Vec3::ZERO, feature: None }));
    let d = dialog(&h);
    assert_eq!(to_object(d), Some(&Sel::Plane { name: "Under".into(), feature: None }));
    assert_eq!(distance(d), "12.345678 mm");
    assert!(matches!(d.kind, Kind::Extrude { direction: 1, .. }), "the target is below the profile");
}

#[test]
fn with_the_preference_off_a_face_off_the_profile_plane_joins_the_profiles() {
    let mut h = scene_with(false);
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
    let d = dialog(&h);
    assert!(to_object(d).is_none(), "the extent stays Distance");
    assert_eq!(d.inputs[0].items.len(), 2, "the top face joins the profiles, as before");
    assert_eq!(distance(d), "10 mm");
    // A parallel construction plane is not taken as a target either.
    let mut h = scene_with(false);
    assert!(!click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: None }));
    assert!(to_object(dialog(&h)).is_none());
}

#[test]
fn returning_to_object_restores_its_pick_and_face_extension_without_affecting_distance() {
    let mut h = scene_with(false);
    let extent = |h: &mut Harness, value: &str| {
        h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Extent Type:{value}")}})).unwrap();
    };
    extent(&mut h, "To Object");
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: None }));
    h.app.dialog.as_mut().unwrap().extra.insert("extend_to_face".into(), json!(true));
    extent(&mut h, "Distance");
    let distance = &apply_commands(&h.app, dialog(&h)).unwrap()[0].1;
    assert!(distance.get("to").is_none());
    assert!(distance.get("extend_to_face").is_none());
    extent(&mut h, "To Object");
    let restored = &apply_commands(&h.app, dialog(&h)).unwrap()[0].1;
    assert_eq!(restored["to"], json!({"plane": "Lid"}));
    assert_eq!(restored["extend_to_face"], json!(true));
}

#[test]
fn manual_to_object_accepts_a_parallel_plane_with_automatic_switching_off() {
    let mut h = scene_with(false);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
    assert!(!click(&mut h, |_| Hit::Plane { name: "YZ".into(), point: Vec3::new(0.0, 5.0, 5.0), feature: None }));
    assert!(!click(&mut h, |_| Hit::Plane { name: "XY".into(), point: Vec3::new(5.0, 5.0, 0.0), feature: None }));
    assert!(to_object(dialog(&h)).is_none());
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: None }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to"], json!({"plane": "Lid"}));
    assert!((solidcraft_engine::extrude_reach(&h.app.session, &commands[0].1).unwrap() - 25.0).abs() < 1e-9);
}

/// Two Sides: the second side's To Object takes a construction plane too, as the first side's does
/// (#32835).
#[test]
fn second_side_to_object_accepts_a_parallel_plane() {
    let mut h = scene_with(false);
    let d = h.app.dialog.as_mut().unwrap();
    if let Kind::Extrude { direction, .. } = &mut d.kind {
        *direction = crate::dialogs::TWO_SIDES;
    }
    crate::dialogs::set_object(&mut d.inputs, &mut d.active, crate::dialogs::TO_OBJECT2, true);
    assert_eq!(dialog(&h).active_input().unwrap().label, crate::dialogs::TO_OBJECT2);
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: None }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to2"], json!({"plane": "Lid"}), "{commands:?}");
}

#[test]
fn manual_to_object_accepts_a_parallel_plane_when_thin_extrude_is_on() {
    let mut h = scene();
    h.step(&json!({"widget": "Thin extrude"})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::new(5.0, 5.0, 25.0), feature: None }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to"], json!({"plane": "Lid"}));
    assert!((solidcraft_engine::extrude_reach(&h.app.session, &commands[0].1).unwrap() - 25.0).abs() < 1e-9);
}

/// A thin wall picked by its curves rather than a profile: To Object still takes a parallel plane
/// (the curves' sketch plane is the reference), and OK builds the wall down to it. The click was
/// ignored with no message, as the curves gave no plane (#21033).
#[test]
fn thin_extrude_picked_by_curves_takes_a_parallel_plane_as_its_to_object() {
    let mut h = scene();
    h.step(&json!({"widget": "Thin extrude"})).unwrap();
    h.frames(2);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    // The picked profile's curves (a profile alone now walls its outline as `profiles`, #29484).
    let curves = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().profiles[0].curve_ids();
    let picks: Vec<Sel> = curves.into_iter().map(|id| Sel::SketchCurve { id, sketch: Some(sketch) }).collect();
    assert_eq!(picks.len(), 4);
    h.app.dialog.as_mut().unwrap().inputs[0].items = picks;
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
    assert!(click(&mut h, |_| Hit::Plane { name: "Under".into(), point: Vec3::ZERO, feature: None }));
    assert!(matches!(dialog(&h).inputs[0].items.as_slice(), [Sel::SketchCurve { .. }, _, _, _]), "the curves stay the picks");
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["thin"], json!(true));
    assert_eq!(commands[0].1["to"], json!({"plane": "Under"}));

    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let state = crate::open_meshing::session_world(&h.app.session);
    let volume: f64 = state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
    // The box (8000), the cylinder (750 pi) and a 2 mm wall centred on the 10 x 10 outline,
    // 12.345678 mm deep ((12^2 - 8^2) x 12.345678): a fixed reference, mm^3.
    assert!((volume - 11343.848730).abs() < 1.0, "{volume}");
}

/// #19671: choosing To Object in the Extent Type selects the To Object field, so the next click
/// in the view picks the face to run to. The field is already there when the extent was To
/// Object before, and the choice takes the pick back then too.
#[test]
fn choosing_to_object_selects_the_to_object_field() {
    let mut h = scene_with(false);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
    // The profiles take the pick, and choosing To Object again gives it back.
    if let Some(d) = h.app.dialog.as_mut() {
        d.active = 0;
    }
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
}

/// A snap point (the end of a sketch line, woken by hovering the line) reaches the dialog as a
/// vertex of no body. To Object and From Object take it as the place to extrude to or from (#17394).
#[test]
fn to_and_from_object_take_a_snap_point() {
    let mut h = scene_with(false);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "To Object");
    let end = Vec3::new(5.0, 5.0, 30.0);
    assert!(click(&mut h, |_| Hit::Vertex { body: String::new(), point: end }), "a sketch line's end is a To Object");
    assert_eq!(to_object(dialog(&h)), Some(&Sel::Vertex { body: String::new(), point: end }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to"], json!([5.0, 5.0, 30.0]));
    assert!((solidcraft_engine::extrude_reach(&h.app.session, &commands[0].1).unwrap() - 30.0).abs() < 1e-9);

    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Start"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Start:From Object"}})).unwrap();
    assert_eq!(dialog(&h).active_input().unwrap().label, "From Object");
    assert!(click(&mut h, |_| Hit::Vertex { body: String::new(), point: Vec3::new(5.0, 5.0, 4.0) }), "and a From Object");
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["from"], json!([5.0, 5.0, 4.0]));
}

#[test]
fn manual_from_object_accepts_parallel_and_coplanar_planes() {
    for automatic in [false, true] {
        let mut h = scene_with(automatic);
        h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Start"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Start:From Object"}})).unwrap();
        assert_eq!(dialog(&h).active_input().unwrap().label, "From Object");
        assert!(!click(&mut h, |_| Hit::Plane { name: "YZ".into(), point: Vec3::new(0.0, 5.0, 5.0), feature: None }));
        assert!(dialog(&h).active_input().unwrap().items.is_empty());

        for name in ["Lid", "XY", "Under"] {
            // Browser plane picks carry no point; use the plane's exact world origin.
            assert!(click(&mut h, |_| Hit::Plane { name: name.into(), point: Vec3::ZERO, feature: None }), "{name}, automatic={automatic}");
            let d = dialog(&h);
            assert_eq!(d.active_input().unwrap().label, "From Object");
            assert!(to_object(d).is_none(), "a start pick must not change the end extent");
            assert_eq!(d.inputs[0].items.len(), 1);
            assert_eq!(distance(d), "10 mm");
            let commands = apply_commands(&h.app, d).unwrap();
            assert_eq!(commands[0].1["from"], json!({"plane": name}));
            assert!(commands[0].1.get("to").is_none());
        }

        // Refusing a crossing plane must preserve the previous valid start.
        assert!(!click(&mut h, |_| Hit::Plane { name: "YZ".into(), point: Vec3::ZERO, feature: None }));
        let commands = apply_commands(&h.app, dialog(&h)).unwrap();
        assert_eq!(commands[0].1["from"], json!({"plane": "Under"}));

        assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
        let commands = apply_commands(&h.app, dialog(&h)).unwrap();
        assert_eq!(commands[0].1["from"], json!([40.0, 10.0, 20.0]));
        assert!(click(&mut h, |h| Hit::Vertex { body: dialog_body(h), point: Vec3::new(50.0, 20.0, 0.0) }));
        let commands = apply_commands(&h.app, dialog(&h)).unwrap();
        assert_eq!(commands[0].1["from"], json!([50.0, 20.0, 0.0]));
        assert!(to_object(dialog(&h)).is_none());
    }
}

#[test]
fn manual_from_object_keeps_the_selected_end_plane() {
    let mut h = scene();
    assert!(click(&mut h, |_| Hit::Plane { name: "Lid".into(), point: Vec3::ZERO, feature: None }));
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Start"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Start:From Object"}})).unwrap();
    assert!(click(&mut h, |_| Hit::Plane { name: "Under".into(), point: Vec3::ZERO, feature: None }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["from"], json!({"plane": "Under"}));
    assert_eq!(commands[0].1["to"], json!({"plane": "Lid"}));
}

#[test]
fn the_preference_starts_on() {
    assert!(Harness::new().app.preferences.extrude_auto_to_object);
}

/// The scene with the box's top face (z = 20) picked as the profile instead of the sketch.
fn face_profile_scene() -> Harness {
    let mut h = scene();
    let top = face_sel(&h.app.session, Vec3::new(40.0, 10.0, 20.0)).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![top];
    h.frames(2);
    h
}

#[test]
fn face_profile_then_the_opposite_face_is_the_target() {
    let mut h = face_profile_scene();
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 0.0))));
    let d = dialog(&h);
    assert!(matches!(to_object(d), Some(Sel::Face { .. })), "the bottom face is where it goes to");
    assert_eq!(d.inputs[0].items.len(), 1, "the top face stays the only profile");
    let commands = apply_commands(&h.app, d).unwrap();
    assert!(commands[0].1.get("to").is_some());
    let reach = solidcraft_engine::extrude_reach(&h.app.session, &commands[0].1).unwrap();
    assert!((reach + 20.0).abs() < 1e-9, "{reach}: 20 mm down through the body");
}

#[test]
fn face_profile_then_a_parallel_face_of_another_body_is_the_target() {
    let mut h = face_profile_scene();
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(70.0, 10.0, 30.0))));
    let d = dialog(&h);
    assert!(matches!(to_object(d), Some(Sel::Face { .. })));
    assert_eq!(d.inputs[0].items.len(), 1);
}

#[test]
fn a_side_face_is_a_target_at_its_picked_point() {
    let mut h = face_profile_scene();
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(50.0, 10.0, 10.0))));
    let d = dialog(&h);
    assert!(matches!(to_object(d), Some(Sel::Face { .. })), "a non-parallel planar face is taken as the target");
    assert_eq!(d.inputs[0].items.len(), 1);
}

#[test]
fn clicking_into_the_profiles_box_adds_an_off_plane_face_as_a_profile() {
    let mut h = scene();
    let at = crate::scenario::rect_of("dialog:field:Profiles").expect("the Profiles field is drawn").center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert!(click(&mut h, |h| face_hit(h, Vec3::new(40.0, 10.0, 20.0))));
    let d = dialog(&h);
    assert!(to_object(d).is_none(), "the box was chosen, so the pick is a profile");
    assert_eq!(d.inputs[0].items.len(), 2);
}

/// The box (8000 mm³) and the cylinder (750 pi mm³) of the scene taken off the volume of every
/// body: what the extrude made, mm³.
fn volume_made(h: &Harness) -> f64 {
    let state = crate::open_meshing::session_world(&h.app.session);
    let all: f64 = state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
    all - 8000.0 - 750.0 * std::f64::consts::PI
}

/// OK, then [`volume_made`].
fn volume_after_ok(h: &mut Harness) -> f64 {
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    volume_made(h)
}

/// A plane at a slant to the profile is a To Object too (#5995): the end is cut along it
/// (#8527). A plane the extrusion runs along (YZ) gives no end and is still refused.
#[test]
fn manual_to_object_takes_a_slanted_plane_and_cuts_the_end_along_it() {
    let mut h = scene_after(false, |h| {
        let slope = json!({"a": {"point": [0, 0, 20]}, "b": {"point": [20, 0, 30]}, "c": {"point": [0, 10, 20]}, "name": "Slope"});
        h.app.run("construct.plane.three_points", slope).unwrap();
    });
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert!(!click(&mut h, |_| Hit::Plane { name: "YZ".into(), point: Vec3::new(0.0, 5.0, 5.0), feature: None }));
    // As the view picks it: with its feature id, which the command is given (#28984).
    let slope = h.app.session.doc.find_feature("Slope").unwrap().id;
    assert!(click(&mut h, |_| Hit::Plane { name: "Slope".into(), point: Vec3::new(5.0, 5.0, 22.5), feature: Some(slope) }));
    assert_eq!(to_object(dialog(&h)), Some(&Sel::Plane { name: "Slope".into(), feature: Some(slope) }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to"], json!({"plane": slope.to_string()}));
    // The 10 x 10 profile up to z = 20 + x / 2: 10 x the integral of (20 + x / 2) over x 0..10.
    let volume = volume_after_ok(&mut h);
    assert!((volume - 2250.0).abs() < 1e-6, "{volume}");
}

/// A construction point is a To Object: the extrude ends on the plane through it, parallel to
/// the profile (#8527).
#[test]
fn manual_to_object_takes_a_construction_point() {
    let mut h = scene_after(false, |h| {
        h.app.run("construct.point.vertex", json!({"point": {"point": [5, 5, 18]}, "name": "Tip"})).unwrap();
    });
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    let tip = h.app.session.doc.find_feature("Tip").unwrap().id;
    assert!(click(&mut h, |_| Hit::ConstructionPoint { name: "Tip".into(), feature: Some(tip) }));
    assert_eq!(to_object(dialog(&h)), Some(&Sel::ConstructionPoint { name: "Tip".into(), feature: Some(tip) }));
    let commands = apply_commands(&h.app, dialog(&h)).unwrap();
    assert_eq!(commands[0].1["to"], json!({"construct_point": tip.to_string()}));
    // 10 x 10 x 18 mm.
    let volume = volume_after_ok(&mut h);
    assert!((volume - 1800.0).abs() < 1e-6, "{volume}");
}

/// A plane picked as To Object stays the plane: when a parameter moves it after OK, the
/// extrude follows it (#8527). Before, the pick was the plane's origin, fixed where it was.
#[test]
fn a_plane_picked_as_to_object_is_followed_when_it_moves() {
    let mut h = scene_after(false, |h| {
        h.app.run("parameters.add", json!({"name": "H", "expression": "25 mm"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Ceiling"})).unwrap();
    });
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    assert!(click(&mut h, |_| Hit::Plane { name: "Ceiling".into(), point: Vec3::ZERO, feature: None }));
    // 10 x 10 x 25 mm, then 10 x 10 x 40 mm.
    let volume = volume_after_ok(&mut h);
    assert!((volume - 2500.0).abs() < 1e-6, "{volume}");
    h.app.run("parameters.change", json!({"name": "H", "expression": "40 mm"})).unwrap();
    h.frames(2);
    let volume = volume_made(&h);
    assert!((volume - 4000.0).abs() < 1e-6, "{volume}");
}

/// A base, a target 30 mm above it, and a 20 x 20 profile sketched on the base's top face; the
/// Extrude dialog open with the profile picked and the operation chosen as Join.
fn join_to_scene() -> Harness {
    join_to_scene_with(|_| {})
}

/// [`join_to_scene`], with `more` run after the base and the target are made.
fn join_to_scene_with(more: impl FnOnce(&mut Harness)) -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 40], "length": 40, "width": 40, "height": 20, "body_name": "Target"})).unwrap();
    more(&mut h);
    let sketch = h.app.run("sketch.create", json!({"plane": {"face": [20, 20, 10]}, "name": "Top"})).unwrap()["sketch"].as_u64().unwrap();
    let plane = h.app.session.model.state().sketch(sketch).unwrap().plane;
    let at = |x: f64, y: f64| {
        let p = plane.to_local(Vec3::new(x, y, 10.0));
        json!([p.x, p.y])
    };
    h.app.run("sketch.rectangle.two_point", json!({"p0": at(10.0, 10.0), "p1": at(30.0, 30.0)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    set_operation(&mut h, 1);
    h
}

/// Choose the operation by hand (an index of `dialogs::OPS`), as the Operation row does.
fn set_operation(h: &mut Harness, op: usize) {
    if let Some(Kind::Extrude { operation, auto_op, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = op;
        *auto_op = false;
    }
    h.frames(3);
}

/// Pick the To Object at `p` as a click into the To Object box does.
fn pick_to(h: &mut Harness, p: Vec3) {
    let sel = face_sel(&h.app.session, p).expect("a face there");
    let d = h.app.dialog.as_mut().unwrap();
    crate::dialogs::preset_to_object(d, true);
    d.inputs.iter_mut().find(|i| i.label == "To Object").unwrap().items = vec![sel];
    h.frames(3);
}

/// Turn the direction to Two Sides and pick the second side's To Object at `p`, as the Extent
/// Type 2 row and a click into its box do.
fn pick_to2(h: &mut Harness, p: Vec3) {
    let sel = face_sel(&h.app.session, p).expect("a face there");
    let d = h.app.dialog.as_mut().unwrap();
    if let Kind::Extrude { direction, .. } = &mut d.kind {
        *direction = crate::dialogs::TWO_SIDES;
    }
    crate::dialogs::set_object(&mut d.inputs, &mut d.active, crate::dialogs::TO_OBJECT2, true);
    d.inputs.iter_mut().find(|i| i.label == crate::dialogs::TO_OBJECT2).unwrap().items = vec![sel];
    h.frames(3);
}

fn target_bodies(d: &Dialog) -> Vec<String> {
    d.inputs.iter().find(|i| i.label == "Target Bodies").map(|i| i.items.body_names()).unwrap_or_default()
}

fn remove_target(h: &mut Harness, name: &str) {
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs.iter_mut().find(|i| i.label == "Target Bodies").unwrap().items.retain(|x| !matches!(x, Sel::Body { name: n } if n == name));
    h.frames(3);
}

/// The parameters OK gives `solid.extrude`, directly or through an edit's `timeline.redefine`.
fn extrude_params(h: &Harness) -> serde_json::Value {
    let commands = apply_commands(&h.app, dialog(h)).unwrap();
    commands
        .into_iter()
        .find_map(|(id, p)| match id.as_str() {
            "solid.extrude" => Some(p),
            "timeline.redefine" if p["command"] == "solid.extrude" => Some(p["params"].clone()),
            _ => None,
        })
        .expect("an extrude")
}

/// What the empty Target Bodies chip says.
fn targets_chip(h: &Harness) -> Option<&'static str> {
    let d = dialog(h);
    crate::dialogs::empty_field_prompt(d, d.inputs.iter().find(|i| i.label == "Target Bodies").expect("Target Bodies"))
}

/// Target Bodies shows what OK stores as soon as it is known: for a Join, the body the profile
/// was sketched on and, To Object, the body it runs to (#6424). A Cut or Intersect starts at All,
/// every body it meets, wherever it is sketched ([T-6296](https://tickets.solidcraft.io/t/6296)).
#[test]
fn target_bodies_follow_the_default_as_the_picks_change() {
    let mut h = join_to_scene();
    assert_eq!(target_bodies(dialog(&h)), ["Base"], "the sketch's face's body, before OK");
    pick_to(&mut h, Vec3::new(20.0, 20.0, 40.0));
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Target"]);
    let params = extrude_params(&h);
    assert_eq!(params["targets"], json!(["Base", "Target"]));
    assert_eq!(params["to_body_apart"], json!(true));
    assert_eq!(params["participants"], json!([]), "Target Bodies alone say which bodies take part");
    for op in [2, 3] {
        set_operation(&mut h, op);
        assert!(target_bodies(dialog(&h)).is_empty(), "operation {op}: All, not the profile's body (T-6296)");
        let params = extrude_params(&h);
        assert!(params.get("targets").is_none(), "{params}");
        assert_eq!(params["all_bodies_touched"], json!(true));
    }
    set_operation(&mut h, 1);
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Target"]);
    set_operation(&mut h, 0);
    assert!(dialog(&h).inputs.iter().all(|i| i.label != "Target Bodies"), "a new body has none");
}

/// Until a face or profile is picked, Target Bodies is empty and says All: no body is known yet.
#[test]
fn target_bodies_wait_for_a_face_or_profile() {
    let mut h = join_to_scene();
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.frames(3);
    assert!(target_bodies(dialog(&h)).is_empty());
    assert_eq!(targets_chip(&h), Some("All"));
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.frames(3);
    assert_eq!(target_bodies(dialog(&h)), ["Base"]);
}

/// A body taken out of Target Bodies by hand stays out (#18428), and the Join leaves it alone;
/// cleared, the box says All and stays so, and OK names no bodies (`all_bodies_touched`).
#[test]
fn a_target_taken_out_by_hand_stays_out() {
    let mut h = join_to_scene();
    pick_to(&mut h, Vec3::new(20.0, 20.0, 40.0));
    remove_target(&mut h, "Target");
    assert_eq!(target_bodies(dialog(&h)), ["Base"]);
    set_operation(&mut h, 2);
    set_operation(&mut h, 1);
    assert_eq!(target_bodies(dialog(&h)), ["Base"], "a choice by hand stays");
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    h.app.run("solid.extrude", extrude_params(&h)).unwrap();
    let state = h.app.session.model.state();
    assert_eq!(state.bodies.len(), 2, "the target stays its own body");
    assert!((solidcraft_engine::doc::kernel::measure(&state.body("Target").unwrap().body).unwrap().volume - 32_000.0).abs() < 1e-6);
    let mut h = join_to_scene();
    pick_to(&mut h, Vec3::new(20.0, 20.0, 40.0));
    remove_target(&mut h, "Target");
    remove_target(&mut h, "Base");
    assert!(target_bodies(dialog(&h)).is_empty(), "a cleared box stays cleared");
    assert_eq!(targets_chip(&h), Some("All"));
    pick_to(&mut h, Vec3::new(20.0, 20.0, 60.0));
    set_operation(&mut h, 2);
    set_operation(&mut h, 1);
    assert!(target_bodies(dialog(&h)).is_empty(), "nothing is put back in");
    let params = extrude_params(&h);
    assert!(params.get("targets").is_none());
    assert_eq!(params["all_bodies_touched"], json!(true));
    h.app.run("solid.extrude", params).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "every body it touches joins, the To body among them");
}

/// A face Join keeps its host. Choosing All in a new Cut includes hidden bodies.
#[test]
fn choosing_all_explicitly_cuts_hidden_bodies_too() {
    let mut h = join_to_scene();
    h.app.dialog = None;
    h.app.run("browser.visibility", json!({"items": ["Target"], "visible": false})).unwrap();
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app.start("solid.extrude");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    set_operation(&mut h, 1);
    assert_eq!(target_bodies(dialog(&h)), ["Base"], "the profile's body, not the shown ones");
    h.app.dialog = None;
    let floor = floor_sketch(&mut h);
    h.app.start("solid.extrude");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch: floor, index: 0 }];
    set_operation(&mut h, 2);
    assert_eq!(extrude_params(&h)["all_bodies_touched"], true);
    choose_targets(&mut h, "Visible Bodies Only");
    assert_eq!(target_bodies(dialog(&h)), ["Base"]);
    choose_targets(&mut h, "All");
    assert!(target_bodies(dialog(&h)).is_empty());
    assert_eq!(targets_chip(&h), Some("All"));
    let mut params = extrude_params(&h);
    assert!(params.get("targets").is_none());
    assert_eq!(params["all_bodies_touched"], json!(true));
    assert_eq!(params["participants"], json!([]));
    // Through both: the base (16 000 mm³) and the hidden target (32 000) each lose 20 × 20 × their height.
    params["distance"] = json!("70 mm");
    params["direction"] = json!("positive");
    let id = h.app.run("solid.extrude", params).unwrap()["feature"].as_u64().unwrap();
    assert!(h.app.session.doc.feature(id).unwrap().participants.is_empty(), "no shown bodies kept");
    check_volumes(&h, &[("Base", 12_000.0), ("Target", 24_000.0)]);
    h.app.run("browser.visibility", json!({"items": ["Target"], "visible": true})).unwrap();
    check_volumes(&h, &[("Base", 12_000.0), ("Target", 24_000.0)]);
}

/// The same tool crosses both boxes. Hide the upper box with its component's eye or
/// its group's eye. Showing it after OK and rebuilding must leave its 1,600 mm³ intact.
#[test]
fn extrude_leaves_bodies_hidden_by_a_component_or_group_alone() {
    for parts in [false, true] {
        for op in [crate::op_auto::CUT, crate::op_auto::JOIN] {
            let mut h = Harness::new();
            h.app.preferences.extrude_visible_targets = true;
            let mut eye = json!({});
            for (name, z) in [("A", 0), ("B", 8)] {
                if parts {
                    let part = h.app.run("component.create", json!({"name":format!("Part{name}")})).unwrap();
                    eye = json!({"paths":[[part["occurrence"]]]});
                }
                h.app.run("solid.box", json!({"corner":[0,0,z],"length":20,"width":20,"height":4,"body_name":name})).unwrap();
                if parts {
                    h.app.run("component.activate", json!({"component":0})).unwrap();
                }
            }
            if !parts {
                let group = h.app.run("browser.group", json!({"folder":"bodies","name":"Upper","items":["B"]})).unwrap()["group"].as_u64().unwrap();
                eye = json!({"tree_folders":[format!("c0/g{group}")]});
            }
            eye["visible"] = json!(false);
            h.app.run("browser.visibility", eye.clone()).unwrap();
            assert!(!h.app.session.body_visible("B"));
            let sketch = h.app.run("sketch.create", json!({"plane":"XY","offset":-1})).unwrap()["sketch"].as_u64().unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[8,8],"p1":[12,12]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
            h.app.start("solid.extrude");
            h.frames(2);
            let Kind::Extrude { direction, distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("extrude") };
            *direction = 0;
            *distance = "14 mm".into();
            set_operation(&mut h, op);
            assert_eq!(target_bodies(dialog(&h)), ["A"]);
            assert_eq!(extrude_params(&h)["targets"], json!(["A"]));
            h.step(&json!({"widget":"OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
            // A 4 × 4 square removes 4 mm of material or adds the 10 mm outside A.
            let a = if op == crate::op_auto::CUT { 1536.0 } else { 1760.0 };
            check_volumes(&h, &[("A", a), ("B", 1600.0)]);
            eye["visible"] = json!(true);
            h.app.run("browser.visibility", eye).unwrap();
            h.app.run("timeline.compute_all", json!({})).unwrap();
            assert!(h.app.session.body_visible("B"));
            check_volumes(&h, &[("A", a), ("B", 1600.0)]);
        }
    }
}

#[test]
fn extrude_with_every_body_hidden_waits_for_a_visible_target() {
    let mut h = join_to_scene();
    h.app.preferences.extrude_visible_targets = true;
    for op in [crate::op_auto::CUT, crate::op_auto::JOIN] {
        h.app.run("browser.visibility", json!({"items":["Base","Target"],"visible":false})).unwrap();
        set_operation(&mut h, op);
        assert_ne!(targets_chip(&h), Some("All"));
        assert!(apply_commands(&h.app, dialog(&h)).is_err());
        h.app.run("browser.visibility", json!({"items":["Base"],"visible":true})).unwrap();
        h.frames(3);
        assert_eq!(target_bodies(dialog(&h)), ["Base"]);
        assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    }
}

/// Each face makes a separate Cut. Only P has a hidden sibling. Neither the order of
/// the picks nor showing that sibling after OK may change which plate each cut affects.
#[test]
fn extrude_cut_keeps_each_face_in_its_own_part() {
    for reverse in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.extrude_visible_targets = true;
        for (name, x) in [("P", 0), ("Q", 20)] {
            h.app.run("component.create", json!({"name":format!("Part{name}")})).unwrap();
            h.app.run("solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name})).unwrap();
            if name == "P" {
                h.app.run("solid.box", json!({"corner":[2,2,6],"length":6,"width":6,"height":3,"operation":"new","body_name":"Hidden"})).unwrap();
            }
            h.app.run("component.activate", json!({"component":0})).unwrap();
        }
        h.app.run("browser.visibility", json!({"items":["Hidden"],"visible":false})).unwrap();
        let mut faces: Vec<_> = [5.0, 25.0].into_iter().map(|x| face_sel(&h.app.session, Vec3::new(x, 5.0, 10.0)).unwrap()).collect();
        if reverse {
            faces.reverse();
        }
        h.app.start("solid.extrude");
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = faces;
        let Kind::Extrude { direction, distance, smart, .. } = &mut d.kind else { panic!("extrude") };
        // As with Reverse Direction, keep the first face pick from pointing the cut outwards.
        smart.manual_dir = true;
        *direction = 1;
        *distance = "4 mm".into();
        set_operation(&mut h, crate::op_auto::CUT);
        let cmds = apply_commands(&h.app, dialog(&h)).unwrap();
        assert_eq!(cmds.len(), 2);
        let order = if reverse { ["Q", "P"] } else { ["P", "Q"] };
        assert_eq!(target_bodies(dialog(&h)), order);
        for ((cmd, params), name) in cmds.iter().zip(order) {
            assert_eq!(cmd, "solid.extrude");
            assert_eq!(params["direction"], "negative");
            assert_eq!(params["face_body"], name);
            assert_eq!(params["targets"], json!([name]));
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        h.app.run("browser.visibility", json!({"items":["Hidden"],"visible":true})).unwrap();
        h.app.run("timeline.compute_all", json!({})).unwrap();
        check_volumes(&h, &[("P", 600.0), ("Q", 600.0), ("Hidden", 108.0)]);
    }
}

fn choose_targets(h: &mut Harness, mode: &str) {
    h.step(&json!({"click":{"handle":"dialog:Target Bodies"}})).unwrap();
    h.step(&json!({"click":{"handle":format!("dialog:Target Bodies:{mode}")}})).unwrap();
    h.frames(3);
}

#[test]
fn extrude_target_dropdown_defaults_to_all_and_remembers_visible() {
    let mut h = join_to_scene();
    assert!(!h.app.preferences.extrude_visible_targets);
    h.app.run("browser.visibility", json!({"items":["Target"],"visible":false})).unwrap();
    set_operation(&mut h, crate::op_auto::CUT);
    assert_eq!(extrude_params(&h)["all_bodies_touched"], true);
    choose_targets(&mut h, "Visible Bodies Only");
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    let saved = serde_json::to_value(&h.app.preferences).unwrap();
    h.app.preferences = serde_json::from_value(saved).unwrap();
    h.app.dialog = None;
    let sketch = floor_sketch(&mut h);
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    set_operation(&mut h, crate::op_auto::JOIN);
    assert!(h.app.preferences.extrude_visible_targets);
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    choose_targets(&mut h, "All");
    assert!(!h.app.preferences.extrude_visible_targets);
    assert_eq!(extrude_params(&h)["all_bodies_touched"], true);
}

#[test]
fn extrude_face_join_defaults_to_host_until_all_is_chosen() {
    let mut h = join_to_scene();
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    choose_targets(&mut h, "All");
    assert_eq!(extrude_params(&h)["all_bodies_touched"], true);
    h.app.dialog = None;
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    set_operation(&mut h, crate::op_auto::JOIN);
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
}

/// The hidden-body notice in #28521 reads the completed preview. Switching scopes
/// must update that same set of replaced bodies before OK.
#[test]
fn extrude_join_preview_follows_the_target_dropdown() {
    let mut h = join_to_scene();
    h.app.dialog = None;
    h.app.run("browser.visibility", json!({"items":["Target"],"visible":false})).unwrap();
    let sketch = floor_sketch(&mut h);
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    let Kind::Extrude { distance, direction, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("extrude") };
    *distance = "70 mm".into();
    *direction = 0;
    set_operation(&mut h, crate::op_auto::JOIN);
    for mode in [None, Some("Visible Bodies Only"), Some("All")] {
        if let Some(choice) = mode {
            choose_targets(&mut h, choice);
        }
        h.settle();
        h.frames_after_preview(3);
        assert_eq!(h.app.preview.answer(), Some(Ok(())), "{mode:?}");
        let replaced = h.app.preview.effective_replaced();
        assert!(replaced.iter().any(|b| b == "Base"), "{mode:?}: {replaced:?}");
        assert_eq!(replaced.iter().any(|b| b == "Target"), mode != Some("Visible Bodies Only"), "{mode:?}: {replaced:?}");
        let note = crate::dialogs::targets::hidden_joined_note(&h.app, crate::op_auto::JOIN);
        assert_eq!(note.is_some(), mode != Some("Visible Bodies Only"), "{mode:?}: {note:?}");
    }
}

#[test]
fn extrude_select_bodies_never_falls_back_to_all_when_empty() {
    let mut h = join_to_scene();
    set_operation(&mut h, crate::op_auto::CUT);
    choose_targets(&mut h, "Select Bodies");
    assert!(apply_commands(&h.app, dialog(&h)).is_err());
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[d.active].label, "Target Bodies");
    d.pick(&h.app.session, Sel::Body { name: "Base".into() });
    h.frames(3);
    assert_eq!(extrude_params(&h)["targets"], json!(["Base"]));
    h.step(&json!({"click":{"handle":"dialog:clear:Bodies"}})).unwrap();
    h.frames(3);
    assert!(apply_commands(&h.app, dialog(&h)).is_err());
    assert!(!h.app.preferences.extrude_visible_targets);
    choose_targets(&mut h, "All");
    assert_eq!(extrude_params(&h)["all_bodies_touched"], true);
}

/// An extrude made with no targets while a body was hidden keeps the shown bodies as its
/// participants (#2464). Editing it shows them in Target Bodies, and clearing the box there makes
/// it take every body it touches.
#[test]
fn editing_an_extrude_shows_its_participants_in_target_bodies() {
    let mut h = join_to_scene();
    h.app.dialog = None;
    let floor = floor_sketch(&mut h);
    h.app.run("browser.visibility", json!({"items": ["Target"], "visible": false})).unwrap();
    h.app.run("solid.extrude", json!({"sketch": floor, "distance": 70, "operation": "cut", "name": "Hole"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Target"], "visible": true})).unwrap();
    assert_eq!(h.app.session.doc.find_feature("Hole").unwrap().participants, ["Base"]);
    check_volumes(&h, &[("Base", 12_000.0), ("Target", 32_000.0)]);
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Hole"}})).unwrap();
    h.frames(8);
    assert_eq!(target_bodies(dialog(&h)), ["Base"], "what it changes");
    remove_target(&mut h, "Base");
    assert_eq!(targets_chip(&h), Some("All"));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none(), "OK closed it");
    assert!(h.app.session.doc.find_feature("Hole").unwrap().participants.is_empty());
    check_volumes(&h, &[("Base", 12_000.0), ("Target", 24_000.0)]);
}

/// A 20 × 20 profile on the XY plane under the base, on no body's face: the sketch's id.
fn floor_sketch(h: &mut Harness) -> u64 {
    let id = h.app.run("sketch.create", json!({"plane": "XY", "name": "Floor"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    id
}

fn check_volumes(h: &Harness, expected: &[(&str, f64)]) {
    let state = h.app.session.model.state();
    for (name, volume) in expected {
        let measured = solidcraft_engine::doc::kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
        assert!((measured - volume).abs() < 1e-6, "{name}: {measured}, expected {volume}");
    }
}

/// Editing a Join To Object made before the body it runs to was one of its targets, which joins
/// that body whatever they say, shows that body in Target Bodies, and OK makes them decide.
/// One made since keeps the targets it was given.
#[test]
fn editing_a_join_to_object_shows_the_body_it_joins_in_target_bodies() {
    for (apart, shown) in [(false, vec!["Base", "Target"]), (true, vec!["Base"])] {
        let mut h = join_to_scene();
        h.app.dialog = None;
        let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
        h.app
            .run(
                "solid.extrude",
                json!({"sketch": sketch, "to": [20, 20, 40], "operation": "join", "targets": ["Base"], "to_body_apart": apart, "name": "Post"}),
            )
            .unwrap();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Post"}})).unwrap();
        h.frames(8);
        assert_eq!(target_bodies(dialog(&h)), shown, "to_body_apart: {apart}");
        let params = extrude_params(&h);
        assert_eq!(params["targets"], json!(shown));
        assert_eq!(params["to_body_apart"], json!(true));
    }
}

/// Two Sides with the second side To Object on another body (#24929): Target Bodies takes that
/// body as it takes the first side's, OK stores it among the targets, and taken out by hand it
/// stays out and stays its own body. Editing an older Join, which joined it whatever its targets
/// said, shows it in Target Bodies.
#[test]
fn target_bodies_take_the_body_the_second_side_runs_to() {
    let under = |h: &mut Harness| {
        h.app.run("solid.box", json!({"corner": [0, 0, -30], "length": 40, "width": 40, "height": 10, "body_name": "Under"})).unwrap();
    };
    let mut h = join_to_scene_with(under);
    pick_to2(&mut h, Vec3::new(20.0, 20.0, -20.0));
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Under"]);
    let params = extrude_params(&h);
    assert!(params.get("to2").is_some() && params.get("to").is_none(), "{params}");
    assert_eq!(params["targets"], json!(["Base", "Under"]));
    assert_eq!(params["to_body_apart"], json!(true));
    pick_to(&mut h, Vec3::new(20.0, 20.0, 40.0));
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Target", "Under"], "each side's To body, the first side's first");
    set_operation(&mut h, 2);
    assert!(target_bodies(dialog(&h)).is_empty(), "a Cut takes neither To body, nor the profile's body: All (T-6296)");
    set_operation(&mut h, 1);
    remove_target(&mut h, "Under");
    set_operation(&mut h, 2);
    set_operation(&mut h, 1);
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Target"], "taken out by hand, it stays out");
    h.app.run("solid.extrude", extrude_params(&h)).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 2, "the base and the target join; the body under them stays");
    check_volumes(&h, &[("Under", 16_000.0)]);

    // An older Join whose second side joined that body whatever its targets said.
    let mut h = join_to_scene_with(under);
    h.app.dialog = None;
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app
        .run(
            "solid.extrude",
            json!({"sketch": sketch, "distance": 5, "to2": [20, 20, -20], "operation": "join", "targets": ["Base"], "to_body_apart": false, "name": "Post"}),
        )
        .unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Post"}})).unwrap();
    h.frames(8);
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Under"]);
    let params = extrude_params(&h);
    assert_eq!(params["targets"], json!(["Base", "Under"]));
    assert_eq!(params["to_body_apart"], json!(true));
}

/// After Apply, the window's next extrude starts Target Bodies afresh: the box Apply emptied was
/// not cleared by hand, so the next profile's body fills it, not All.
#[test]
fn after_apply_target_bodies_follow_the_next_profile() {
    let mut h = join_to_scene();
    assert_eq!(target_bodies(dialog(&h)), ["Base"]);
    h.step(&json!({"click": {"handle": "dialog:apply"}})).unwrap();
    for _ in 0..500 {
        h.frames(1);
        if h.app.applying.is_none() {
            break;
        }
    }
    h.frames(3);
    assert!(h.app.dialog.is_some(), "Apply keeps the window open");
    assert!(target_bodies(dialog(&h)).is_empty(), "nothing picked yet");
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.frames(3);
    assert_eq!(target_bodies(dialog(&h)), ["Base"], "the next profile's body, not All");
}

/// Editing an older Join To Object whose To body is hidden shows that body in Target Bodies, as it
/// does a shown one: the extrude joins it whatever its targets say, and OK unchanged keeps it
/// joined.
#[test]
fn editing_an_older_join_to_object_keeps_its_hidden_to_body_joined() {
    let mut h = join_to_scene();
    h.app.dialog = None;
    h.app.run("browser.visibility", json!({"items": ["Target"], "visible": false})).unwrap();
    let sketch = h.app.session.doc.find_feature("Top").unwrap().id;
    h.app
        .run(
            "solid.extrude",
            json!({"sketch": sketch, "to": [20, 20, 40], "operation": "join", "targets": ["Base"], "to_body_apart": false, "name": "Post"}),
        )
        .unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "the hidden target joins");
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Post"}})).unwrap();
    h.frames(8);
    assert_eq!(target_bodies(dialog(&h)), ["Base", "Target"]);
    assert_eq!(extrude_params(&h)["targets"], json!(["Base", "Target"]));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none(), "OK closed it");
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "the hidden target stays joined");
}

/// The frames that draw one To Object pick ask for its height once, not at every frame: on a
/// face among complex fillets each answer held the window for seconds (#30787).
#[test]
fn a_to_object_pick_is_measured_once_for_the_frames_that_draw_it() {
    let mut h = scene_with(false);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    let before = crate::canvas::heights_found();
    assert!(click(&mut h, curved_hit));
    h.frames(10);
    assert_eq!(crate::canvas::heights_found() - before, 1);
}

/// A kept height is the one the model gives, for each end, place and model of its own.
#[test]
fn a_kept_object_height_is_the_models_own() {
    use solidcraft_engine::doc::ObjectEnd;
    let with_radius = |radius: f64| {
        let mut h = Harness::new();
        h.app.run("solid.cylinder", json!({"radius": radius, "height": 30, "base": [70, 10, 0]})).unwrap();
        crate::open_meshing::session_world(&h.app.session)
    };
    let worlds = [with_radius(5.0), with_radius(4.0)];
    let plane = cad_values::Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap();
    // Both ways along the line through the cylinder's middle, and off it.
    let asked = [(66.0, 10.0), (74.0, 10.0), (66.0, 12.0)].map(|(x, y)| (Vec3::new(0.0, y, 5.0), Vec3::new(x, y, 5.0)));
    let mut answers = Vec::new();
    for _ in 0..3 {
        for st in &worlds {
            for end in [ObjectEnd::From, ObjectEnd::To] {
                for (centre, p) in asked {
                    let kept = crate::canvas::object_height(st, end, &plane, centre, p);
                    assert_eq!(crate::canvas::object_height(st, end, &plane, centre, p).to_bits(), kept.to_bits(), "asked again");
                    assert_eq!(kept.to_bits(), end.height(st, &plane, centre, p).to_bits(), "the model's own");
                    answers.push(kept);
                }
            }
        }
    }
    // The near side of the first cylinder and of the second, along X.
    assert!((answers[0] - 65.0).abs() < 1e-9 && (answers[6] - 66.0).abs() < 1e-9, "{answers:?}");
}
