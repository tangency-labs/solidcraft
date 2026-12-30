//! Look At on a sketch (#3198): it faces the sketch and frames its geometry, not its plane's
//! origin, so a sketch drawn far from the origin (an imported part placed there) stays in view.

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;

/// A 20 × 30 rectangle at x 330–350, y 475–505 on the XY plane raised 8 mm, as an imported part
/// rebuilt where it was placed; the camera jumps straight to where Look At sends it.
fn far_sketch() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 8, "name": "Far"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [330, 475], "p1": [350, 505]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = h.app.session.doc.find_feature("Far").map(|f| f.id).unwrap();
    (h, id)
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-6
}

/// The camera's view half-width (mm) the rectangle needs: its half diagonal.
const HALF_DIAGONAL: f64 = 18.027_756_377_319_946;

#[test]
fn the_menus_look_at_frames_a_sketch_far_from_the_origin() {
    let (mut h, id) = far_sketch();
    h.app.cam.distance = 20.0;
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Sketch { id });
    let look = items.iter().find(|i| i.id == "ui.lookAt").cloned().expect("the sketch menu has Look At");
    crate::context_menu::run_item(&mut h.app, &look, egui::Pos2::ZERO);
    assert!(near(h.app.cam.target, Vec3::new(340.0, 490.0, 8.0)), "centred on the rectangle, not the plane's origin: {:?}", h.app.cam.target);
    assert!((h.app.cam.back() - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-6, "facing the sketch from above");
    let need = HALF_DIAGONAL / 0.4 * 1.15;
    assert!(h.app.cam.distance >= need - 1e-6, "zoomed out to fit it: {} < {need}", h.app.cam.distance);
}

#[test]
fn look_at_on_the_active_sketch_keeps_a_wider_zoom() {
    let (mut h, id) = far_sketch();
    h.app.session.active_sketch = Some(id);
    h.app.cam.distance = 5000.0;
    crate::dialogs::look_at_sketch(&mut h.app);
    assert!(near(h.app.cam.target, Vec3::new(340.0, 490.0, 8.0)), "{:?}", h.app.cam.target);
    assert_eq!(h.app.cam.distance, 5000.0, "it never zooms in on a zoom the user chose");
}

/// A key given to Look At faces the open sketch with nothing selected, as the navigation bar's
/// button (which shows that key) and Ctrl+8 do; it used to do nothing there, because Normal to
/// Selection is disabled without a planar face or plane.
#[test]
fn look_ats_own_key_faces_the_open_sketch_with_nothing_selected() {
    let (mut h, id) = far_sketch();
    h.app.session.active_sketch = Some(id);
    crate::keymap::bind(&mut h.app, "view.normal_to", "N", true).unwrap();
    h.app.cam.yaw = 0.7;
    h.app.cam.pitch = 0.4;
    assert!(h.app.session.selection.is_empty());
    crate::keymap::press(&mut h.app, "N", false);
    assert!((h.app.cam.back() - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-6, "facing the sketch: {:?}", h.app.cam.back());
    assert!(near(h.app.cam.target, Vec3::new(340.0, 490.0, 8.0)), "{:?}", h.app.cam.target);
    // Holding the key does not turn the view to the other side and back.
    crate::keymap::press(&mut h.app, "N", true);
    assert!((h.app.cam.back() - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-6, "a repeat changes nothing: {:?}", h.app.cam.back());
}

/// With a profile of the open sketch selected, Look At still frames the whole sketch, squared to
/// the screen; with the sketch finished, its key looks straight at the profile (#33732).
#[test]
fn look_ats_own_key_keeps_the_open_sketch_and_faces_a_finished_ones_profile() {
    let (mut h, id) = far_sketch();
    crate::keymap::bind(&mut h.app, "view.normal_to", "N", true).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: id, index: 0 }];
    for open in [true, false] {
        h.app.session.active_sketch = open.then_some(id);
        h.app.cam.yaw = 0.7;
        h.app.cam.pitch = 0.4;
        crate::keymap::press(&mut h.app, "N", false);
        h.settle();
        assert!((h.app.cam.back() - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-6, "open {open}: {:?}", h.app.cam.back());
        if open {
            let (right, _, _) = h.app.cam.basis();
            assert!(right.x.abs() > 0.999, "the open sketch's x to the right: {right:?}");
        }
    }
}

#[test]
fn an_empty_sketch_keeps_its_planes_origin() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 8})).unwrap();
    h.app.cam.distance = 123.0;
    crate::dialogs::look_at_sketch(&mut h.app);
    assert!(near(h.app.cam.target, Vec3::new(0.0, 0.0, 8.0)), "{:?}", h.app.cam.target);
    assert_eq!(h.app.cam.distance, 123.0);
}

#[test]
fn look_at_edge_menu_and_ctrl_8_share_the_camera_and_flip() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.box", json!({"body_name":"Block","length":40,"width":30,"height":10})).unwrap();
    h.settle();
    h.app.run("select.set", json!({"items":[{"type":"edge","body":"Block","point":[7,0,10]}]})).unwrap();
    let selection = h.app.session.selection.clone();
    let before = h.app.cam;
    for (preset, command) in [("fusion", "ui.lookAt"), ("solidworks", "view.normal_to")] {
        h.app.preferences.navigation.nav = preset.into();
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        let look = items.iter().find(|i| i.id == command && i.enabled).unwrap();
        crate::context_menu::run_item(&mut h.app, look, egui::Pos2::ZERO);
        assert!(h.app.session.camera.is_none(), "the menu should follow the view immediately for {preset}");
        h.frames(90);
        let back = h.app.cam.back();
        assert!(back.x.abs() > 0.999999);
        h.step(&json!({"key":"8","cmd":true})).unwrap();
        h.frames(90);
        assert!(h.app.cam.back().dist(-back) < 2e-6);
        assert_eq!((h.app.cam.distance, h.app.cam.fov), (before.distance, before.fov));
        assert_eq!(h.app.session.selection, selection);
    }
}

/// #38905: a second face sets the top of the view. While the view moves from straight above to
/// straight below and back, that top stays up in every picture on the way.
#[test]
fn look_at_with_a_second_face_keeps_its_top_up_while_the_view_turns_over() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.box", json!({"body_name":"Block","length":40,"width":30,"height":10})).unwrap();
    h.settle();
    let face = |point: [i32; 3]| json!({"type":"face","body":"Block","point":point});
    h.app.run("select.set", json!({"items":[face([20,15,10]), face([40,15,5])]})).unwrap();
    h.app.start("view.normal_to");
    h.frames(2);
    assert!(h.app.cam.back().dist(Vec3::Z) < 1e-6 && h.app.cam.basis().1.dist(Vec3::X) < 1e-6, "{:?}", h.app.cam);
    h.app.preferences.navigation.look_at_anim = true;
    for side in [-Vec3::Z, Vec3::Z] {
        h.app.start("view.normal_to");
        let mut on_the_way = 0;
        while h.app.cam_anim.is_some() {
            h.frames(1);
            assert!(h.app.cam.basis().1.dist(Vec3::X) < 1e-6, "after {on_the_way} pictures: {:?}", h.app.cam);
            on_the_way += 1;
            assert!(on_the_way < 1000, "the view never arrives");
        }
        assert!(on_the_way > 3, "the turn is shown, not jumped");
        assert!(h.app.cam.back().dist(side) < 1e-6, "{:?}", h.app.cam);
    }
}

#[test]
fn wall_hit_uses_the_near_crossing_of_the_selected_face() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"body_name":"Round","radius":5,"height":10})).unwrap();
    h.settle();
    h.app.cam.yaw = 0.;
    h.app.cam.pitch = 0.;
    h.app.cam.fov = 0.;
    h.app.cam.distance = 30.;
    h.app.cam.target = Vec3::new(0., 0., 5.);
    h.app.run("select.set", json!({"items":[{"type":"face","body":"Round","point":[3,-4,5]}]})).unwrap();
    let mut hit = h.app.session.selection[0].clone();
    let solidcraft_engine::Sel::Face { point, .. } = &mut hit else { panic!() };
    *point = Vec3::new(3., -3.99, 5.);
    crate::viewport::refine_face_hit(&h.app, &mut hit);
    let solidcraft_engine::Sel::Face { point, .. } = hit else { panic!() };
    assert!(point.dist(Vec3::new(3., -4., 5.)) < 1e-5);
}

#[test]
fn look_at_wall_menu_and_ctrl_8_share_the_pick_and_flip() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.cylinder", json!({"body_name":"Round","radius":5,"height":10})).unwrap();
    h.settle();
    h.app.run("select.set", json!({"items":[{"type":"face","body":"Round","point":[3,4,5]}]})).unwrap();
    let selection = h.app.session.selection.clone();
    for (preset, command) in [("fusion", "ui.lookAt"), ("solidworks", "view.normal_to")] {
        h.app.preferences.navigation.nav = preset.into();
        h.app.cam.yaw = 0.;
        h.app.cam.pitch = 0.;
        h.app.cam.fov = 0.6;
        let before = h.app.cam;
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        let look = items.iter().find(|i| i.id == command && i.enabled).unwrap();
        crate::context_menu::run_item(&mut h.app, look, egui::Pos2::ZERO);
        h.frames(90);
        let normal = Vec3::new(0.6, 0.8, 0.);
        assert!(h.app.cam.back().dist(normal) < 2e-6);
        h.step(&json!({"key":"8","cmd":true})).unwrap();
        h.frames(90);
        assert!(h.app.cam.back().dist(-normal) < 2e-6);
        assert_eq!((h.app.cam.distance, h.app.cam.fov), (before.distance, before.fov));
        assert_eq!(h.app.session.selection, selection);
    }
}

#[test]
fn look_at_mixed_face_and_edge_menu_accepts_the_rim_of_a_curved_wall() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.nav = "fusion".into();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.cylinder", json!({"body_name":"Round","radius":5,"height":10})).unwrap();
    let wall = json!({"type":"face","body":"Round","point":[3,4,5]});
    let rim = json!({"type":"edge","body":"Round","point":[3,4,10]});
    h.app.run("select.set", json!({"items":[wall,rim]})).unwrap();
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let look = items.iter().find(|i| i.id == "ui.lookAt" && i.enabled).unwrap();
    crate::context_menu::run_item(&mut h.app, look, egui::Pos2::ZERO);
    // The menu also moves the picture sideways, so that the rim is in the middle of the room beside
    // the panels. `view_navigation.rs` checks the target itself.
    assert!(h.app.cam.back().dot(Vec3::Z).abs() > 0.999999);
    assert!((h.app.cam.target.z - 10.).abs() < 1e-6, "{:?}", h.app.cam.target);
}

#[test]
fn finished_curve_menu_offers_both_preserved_zoom_and_whole_sketch_framing() {
    let (mut h, sketch) = far_sketch();
    let id = h.app.session.world_state().unwrap().sketch(sketch).unwrap().sketch.curves[0].id.clone();
    h.app.session.selection = vec![solidcraft_engine::Sel::ExternalSketchCurve { sketch, id }];
    h.app.cam.distance = 20.;
    h.app.cam.pitch = 0.3;
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let normal = items.iter().find(|i| i.id == "view.normal_to" && i.enabled).unwrap();
    crate::context_menu::run_item(&mut h.app, normal, egui::Pos2::ZERO);
    assert!(h.app.cam.back().z > 0.999999);
    assert_eq!(h.app.cam.distance, 20.);
    let look = items.iter().find(|i| i.id == "ui.lookAt" && i.enabled).unwrap();
    crate::context_menu::run_item(&mut h.app, look, egui::Pos2::ZERO);
    assert!(near(h.app.cam.target, Vec3::new(340., 490., 8.)));
    assert!(h.app.cam.distance > 20.);
}

/// A point of a sketch on XY is picked first, then a curve of one on XZ. The menu is the first
/// sketch's, and Normal to Selection faces the curve along Y, as Ctrl+8 does.
#[test]
fn a_curve_picked_after_another_sketchs_point_can_be_faced_from_the_menu() {
    let (mut h, flat) = far_sketch();
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "Upright"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 10]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let upright = h.app.session.doc.find_feature("Upright").map(|f| f.id).unwrap();
    let (point, curve) = {
        let world = h.app.session.world_state().unwrap();
        (world.sketch(flat).unwrap().sketch.points[0].id.clone(), world.sketch(upright).unwrap().sketch.curves[0].id.clone())
    };
    h.app.session.selection = vec![
        solidcraft_engine::Sel::ExternalSketchPoint { sketch: flat, id: point },
        solidcraft_engine::Sel::ExternalSketchCurve { sketch: upright, id: curve },
    ];
    h.app.cam.distance = 20.;
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let edit = items.iter().find(|i| i.id == "ui.editSketch").unwrap();
    assert_eq!(edit.params, Some(json!({"sketch": flat})));
    let normal = items.iter().find(|i| i.id == "view.normal_to" && i.enabled).unwrap();
    crate::context_menu::run_item(&mut h.app, normal, egui::Pos2::ZERO);
    assert!(h.app.cam.back().y.abs() > 0.999999, "{:?}", h.app.cam.back());
    assert_eq!(h.app.cam.distance, 20.);
}

/// The viewport menu's Look At (#4105): the same turn as the navigation bar's, for the planar
/// face under the right-click and for a plane.
#[test]
fn the_viewport_menu_looks_at_a_planar_face() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let body = h.app.session.model.state().bodies[0].clone();
    let face = body.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
    h.app.run("select.set", json!({"items": [{"type": "face", "body": body.name, "index": face.index, "point": face.centroid}]})).unwrap();
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let look = items.iter().find(|i| i.id == "ui.lookAt").cloned().expect("a face's menu has Look At");
    assert!(look.enabled);
    crate::context_menu::run_item(&mut h.app, &look, egui::Pos2::ZERO);
    assert!((h.app.cam.back() - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-6, "facing the top face: {:?}", h.app.cam.back());
}

#[test]
fn the_viewport_menu_looks_at_a_plane_under_the_cursor() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.menu.plane = Some("XZ".to_string());
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let look = items.iter().find(|i| i.id == "ui.lookAt").cloned().expect("a plane's menu has Look At");
    crate::context_menu::run_item(&mut h.app, &look, egui::Pos2::ZERO);
    let normal = cad_values::Plane::named("XZ").unwrap().normal();
    assert!((h.app.cam.back().cross(normal)).len() < 1e-6, "facing the plane along its normal: {:?}", h.app.cam.back());
}

/// #9029: Look At on a non-horizontal sketch squares its axes to the screen (not only faces it).
#[test]
fn look_at_squares_a_vertical_sketch_to_the_screen() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "Wall"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
    crate::dialogs::look_at_sketch(&mut h.app);
    let plane = crate::open_meshing::session_world(&h.app.session).sketch(h.app.session.active_sketch.unwrap()).unwrap().plane;
    let (right, up, back) = h.app.cam.basis();
    assert!((back.cross(plane.normal())).len() < 1e-6, "facing the sketch: back={back:?} n={:?}", plane.normal());
    assert!(right.dot(plane.x).abs() > 0.999, "sketch x to the right: right={right:?} x={:?}", plane.x);
    assert!(up.dot(plane.y) > 0.999, "sketch y upright: up={up:?} y={:?}", plane.y);
}

/// #9029: editing a sketch after its component is turned faces the world plane and squares axes.
#[test]
fn editing_a_sketch_in_a_turned_component_faces_its_world_plane() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("component.create", json!({"name": "Part"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Face"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let occ = h.app.session.doc.occurrences.iter().find(|o| h.app.session.doc.components.iter().any(|c| c.id == o.component && c.name == "Part"));
    let Some(occ) = occ.cloned() else { panic!("Part occurrence") };
    h.app.run("occurrence.ground", json!({"occurrence": occ.id, "grounded": false})).unwrap();
    // Stand the part up: 90° about X so its XY faces world +Y.
    h.app.run("occurrence.move", json!({"occurrence": occ.id, "axis": [1, 0, 0], "angle": "90 deg", "capture": true})).unwrap();
    let id = h.app.session.doc.find_feature("Face").map(|f| f.id).unwrap();
    h.app.edit_sketch(id);
    let plane = crate::open_meshing::session_world(&h.app.session).sketch(id).unwrap().plane;
    let (right, up, back) = h.app.cam.basis();
    assert!((back.cross(plane.normal())).len() < 1e-5, "facing world plane: back={back:?} n={:?}", plane.normal());
    assert!(right.dot(plane.x).abs() > 0.99, "x right: {right:?} vs {:?}", plane.x);
    assert!(up.dot(plane.y) > 0.99, "y up: {up:?} vs {:?}", plane.y);
}

/// #13111: the viewport menu's Look At on a construction plane. It resolved only the origin
/// planes by name, so a plane of the model's own (here one tilted 45°) fell through to the
/// selection's Look At, which does nothing without a selection and left the camera where it was.
#[test]
fn the_viewport_menu_looks_at_a_construction_plane() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app
        .run(
            "construct.plane.three_points",
            json!({"a": {"point": [0, 0, 0]}, "b": {"point": [10, 0, 0]}, "c": {"point": [0, 10, 10]}, "name": "Tilted"}),
        )
        .unwrap();
    let want = crate::dialogs::plane_by_name(&h.app.session, "Tilted").expect("the plane exists");
    assert!(want.normal().z.abs() > 0.1 && want.normal().z.abs() < 0.99, "a tilted plane: {:?}", want.normal());
    let before = h.app.cam.back();
    h.app.menu.plane = Some("Tilted".to_string());
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let look = items.iter().find(|i| i.id == "ui.lookAt").cloned().expect("a plane's menu has Look At");
    crate::context_menu::run_item(&mut h.app, &look, egui::Pos2::ZERO);
    assert!((h.app.cam.back() - before).len() > 1e-3, "the camera moved");
    assert!((h.app.cam.back().cross(want.normal())).len() < 1e-6, "facing the plane along its normal: {:?}", h.app.cam.back());
    assert!(near(h.app.cam.target, want.origin), "centred on the plane's origin: {:?}", h.app.cam.target);
}
