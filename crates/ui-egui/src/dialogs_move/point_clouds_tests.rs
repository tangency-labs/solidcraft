//! Point clouds in Move/Copy (`dialogs_move::point_clouds`).

use serde_json::json;
use solidcraft_engine::doc::ids::ObjectId;

use super::*;
use crate::dialogs_move::point_clouds::moves_cloud;
use crate::selection::{BODY_OR_FEATURE, CLOUD_POINTS};

/// A box, and a point cloud of two points (at the origin and 10 mm along X) beside it.
fn box_and_cloud(name: &str) -> (crate::scenario::Harness, ObjectId) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let dir = std::env::temp_dir().join(format!("solidcraft-move-cloud-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("two.xyz");
    std::fs::write(&path, "0 0 0 255 0 0\n10 0 0 0 255 0\n").unwrap();
    let inserted = h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap();
    let cloud = ObjectId::from_json(&inserted["cloud"]).unwrap();
    (h, cloud)
}

fn cloud_placement(h: &crate::scenario::Harness, cloud: ObjectId) -> Mat {
    h.app.session.doc.point_clouds.iter().find(|c| c.id == cloud).unwrap().transform
}

#[test]
fn a_point_cloud_moves_by_its_placement_in_one_undo_step() {
    let (mut h, cloud) = box_and_cloud("ok");
    open_on_cloud(&mut h.app, cloud);
    h.frames(2);
    assert_eq!(object_of(&h), OBJECT_CLOUDS, "opened from the cloud's menu: Point Clouds");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(clouds(d), vec![cloud]);
    let label = crate::dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, &d.inputs[0], &d.inputs[0].items[0]);
    assert_eq!(label, "two", "Selection names the whole cloud, not the point it was picked by");
    assert!(moves_cloud(&h.app, cloud), "the view draws no dot on the point it was picked by");
    type_x(&mut h, "15 mm");
    let shown = cloud_preview(&h.app, cloud).expect("the view draws the cloud moved");
    assert!((shown[3][0] - 15.0).abs() < 1e-9, "{shown:?}");
    assert!(is_identity(&cloud_placement(&h, cloud)), "the preview leaves the design as it is");
    assert_eq!(command_ids(&h), ["pointcloud.edit"], "no Move feature and no copy");
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let c = h.app.session.doc.point_clouds.iter().find(|c| c.id == cloud).unwrap();
    let far = c.world_point(1).unwrap();
    assert!((far - Vec3::new(25.0, 0.0, 0.0)).len() < 1e-6, "{far:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(is_identity(&cloud_placement(&h, cloud)), "one Undo puts it back");
}

#[test]
fn point_clouds_move_alone_and_each_once() {
    let (mut h, cloud) = box_and_cloud("alone");
    open_on_cloud(&mut h.app, cloud);
    h.frames(2);
    let first = picks(&h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].accept, CLOUD_POINTS, "a click in the view picks a scan point");
    pick(&mut h, body("Body1"));
    assert_eq!(picks(&h), first, "a body is refused while point clouds move");
    pick(&mut h, Sel::PointCloudPoint { cloud, index: 1, point: Vec3::new(10.0, 0.0, 0.0) });
    assert!(picks(&h).is_empty(), "another point of a picked cloud is the same cloud: the click takes it out");
    pick(&mut h, Sel::PointCloudPoint { cloud, index: 1, point: Vec3::new(10.0, 0.0, 0.0) });
    pick(&mut h, Sel::PointCloudPoint { cloud, index: 0, point: Vec3::ZERO });
    assert!(picks(&h).is_empty(), "picked again, and out again by its other point");
    pick(&mut h, first[0].clone());
    assert_eq!(picks(&h), first);
    // Choosing Bodies starts over, on bodies; then a cloud is refused.
    let mut d = h.app.dialog.take().unwrap();
    switch_object(&h.app, &mut d, OBJECT_BODIES);
    assert!(d.inputs[0].items.is_empty() && d.inputs[0].accept == BODY_OR_FEATURE);
    h.app.dialog = Some(d);
    pick(&mut h, body("Body1"));
    pick(&mut h, Sel::PointCloudPoint { cloud, index: 0, point: Vec3::ZERO });
    assert_eq!((picks(&h), object_of(&h)), (vec![body("Body1")], OBJECT_BODIES));
    assert!(!command_ids(&h).contains(&"pointcloud.edit".to_string()));
}

#[test]
fn a_point_cloud_is_never_copied_and_takes_no_parameter() {
    let (mut h, cloud) = box_and_cloud("copy");
    h.app.run("parameters.add", json!({"name": "travel", "expression": "4 mm"})).unwrap();
    open_on_cloud(&mut h.app, cloud);
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("copy".into(), json!(true));
    assert!(!copies(d), "Create Copy has no say over a cloud");
    type_x(&mut h, "travel");
    let refused = commands(&h.app, h.app.dialog.as_ref().unwrap());
    assert!(refused.is_err(), "a placement of numbers can't follow a parameter: {refused:?}");
    type_x(&mut h, "0 mm");
    assert!(command_ids(&h).is_empty(), "a move of nothing runs nothing");
    // Values the move works out into numbers are read as typed: a turn about two axes, and
    // Point to Position's place.
    if let Some(Kind::Move { rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*rx, *ry) = ("travel * 2 deg / 1 mm".into(), "10 deg".into());
    }
    assert!(commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "a parameter in a turn about two axes");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POSITION, &h.app.session.doc);
    let picked = d.inputs[0].items.clone();
    d.inputs = inputs(POINT_TO_POSITION);
    d.inputs[0].items = picked;
    d.inputs[1].items = vec![Sel::PointCloudPoint { cloud, index: 0, point: Vec3::ZERO }];
    type_x(&mut h, "travel");
    assert!(commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "a parameter in Point to Position's place");
}

/// `mode` chosen in the Move Type row, as a click there chooses it.
fn choose_type(h: &mut crate::scenario::Harness, mode: usize) {
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, mode);
    h.app.dialog = Some(d);
    h.frames(2);
}

/// Where the view shows the cloud's point `index`.
fn shown_cloud_point(h: &crate::scenario::Harness, cloud: ObjectId, index: usize) -> Vec3 {
    let c = h.app.session.doc.point_clouds.iter().find(|c| c.id == cloud).unwrap();
    crate::point_clouds::shown(&h.app, c).world_point(index).unwrap()
}

/// Clicks find a moved cloud where it is drawn, and a point picked on it counts from there: 100 mm
/// along X, then Point to Point from the cloud to a corner, puts the picked point on the corner,
/// not 100 mm past it. A From picked again once To is in is taken back by that move, as a body's
/// vertex is.
#[test]
fn a_point_picked_on_a_moved_cloud_counts_from_where_the_view_shows_it() {
    use crate::viewport::Hit;
    let (mut h, cloud) = box_and_cloud("from");
    h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [0, 40, 0]})).unwrap();
    h.app.cam.target = Vec3::new(50.0, 30.0, 0.0);
    h.app.cam.yaw = 0.0;
    h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
    h.app.cam.distance = 300.0;
    open_on_cloud(&mut h.app, cloud);
    h.frames(2);
    choose_type(&mut h, TRANSLATE);
    type_x(&mut h, "100 mm");
    h.frames(2);
    let picked_at = |h: &crate::scenario::Harness, p: Vec3| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, proj.to_screen(p).unwrap());
        hits.into_iter().find_map(|hit| if let Hit::PointCloudPoint { index, point, .. } = hit { Some((index, point)) } else { None })
    };
    assert_eq!(picked_at(&h, Vec3::new(10.0, 0.0, 0.0)), None, "nothing is left where the cloud was");
    let (index, at) = picked_at(&h, Vec3::new(110.0, 0.0, 0.0)).expect("the cloud is found where it is drawn");
    assert_eq!(index, 1);
    near(at, Vec3::new(110.0, 0.0, 0.0));
    // Selection's row marks the point there too, and the view no point of its own.
    let row = picks(&h)[0].clone();
    let Sel::PointCloudPoint { point, .. } = row_item(&h.app, 0, &row) else { panic!("a cloud point") };
    near(point, Vec3::new(100.0, 0.0, 0.0));
    assert!(stands_for_cloud(&h.app, &row));

    choose_type(&mut h, POINT_TO_POINT);
    let click = |h: &mut crate::scenario::Harness, p: Vec3| h.step(&json!({"click": {"world": [p.x, p.y, p.z]}})).unwrap();
    let from = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
    click(&mut h, Vec3::new(110.0, 0.0, 0.0));
    let [Sel::PointCloudPoint { index: 1, point, .. }] = from(&h)[..] else { panic!("From is the clicked point: {:?}", from(&h)) };
    near(point, Vec3::new(110.0, 0.0, 0.0));
    assert!(!stands_for_cloud(&h.app, &from(&h)[0]), "From is marked");
    let corner = Vec3::new(0.0, 40.0, 20.0);
    click(&mut h, corner);
    near(shown_cloud_point(&h, cloud, 1), corner);

    // From again, on the cloud's other point, now shown 10 mm before the corner.
    h.app.dialog.as_mut().unwrap().active = 1;
    h.frames(2);
    click(&mut h, Vec3::new(-10.0, 40.0, 20.0));
    let [Sel::PointCloudPoint { index: 0, point, .. }] = from(&h)[..] else { panic!("From is the other point: {:?}", from(&h)) };
    near(point, Vec3::new(100.0, 0.0, 0.0));
    let d = h.app.dialog.as_ref().unwrap();
    let label = crate::dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, &d.inputs[1], &d.inputs[1].items[0]);
    assert_eq!(label, format!("two · {}", crate::snap_wake::label(point)), "its row names the point kept");
    near(shown_cloud_point(&h, cloud, 0), corner);
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let c = h.app.session.doc.point_clouds.iter().find(|c| c.id == cloud).unwrap();
    near(c.world_point(0).unwrap(), corner);
    near(c.world_point(1).unwrap(), Vec3::new(10.0, 40.0, 20.0));
}

/// The points a cloud moves by take a scan's points only while clouds move, and sketch points
/// either way.
#[test]
fn from_and_to_take_scan_points_only_while_clouds_move() {
    for mode in [FREE, ROTATE, POINT_TO_POINT, POINT_TO_POSITION] {
        let mut d = move_dialog(mode);
        let plain: Vec<_> = d.inputs.iter().skip(1).map(|i| i.accept).collect();
        set_object(&mut d, OBJECT_CLOUDS);
        for (input, plain) in d.inputs.iter().skip(1).zip(&plain) {
            let point = !input.is_axis();
            assert_eq!(input.accept & CLOUD_POINTS != 0, point, "{}", input.label);
            assert_eq!(takes_placement_points(input.accept), takes_placement_points(*plain), "{}", input.label);
        }
        set_object(&mut d, OBJECT_BODIES);
        assert_eq!(d.inputs.iter().skip(1).map(|i| i.accept).collect::<Vec<_>>(), plain);
    }
}

/// `name` chosen in the Object row, with the clicks a user makes.
fn choose_object(h: &mut crate::scenario::Harness, name: &str) {
    h.step(&json!({"click": {"handle": "dialog:Object"}})).unwrap();
    h.step(&json!({"click": {"handle": format!("dialog:Object:{name}")}})).unwrap();
    h.frames(2);
}

/// The Object row goes from Faces (Transform Face's dialog) to Point Clouds, to Bodies and back.
/// Each starts with nothing picked and takes its own kind alone, and what the last one had typed
/// or picked moves nothing.
#[test]
fn object_goes_between_faces_point_clouds_and_bodies() {
    use crate::viewport::{Hit, candidate, dialog_pick};
    let (mut h, cloud) = box_and_cloud("objects");
    let top = Vec3::new(3.0, 5.0, 20.0);
    let index = crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().body.face_at_point(top).unwrap().unwrap();
    let on_face = Hit::Face { body: "Body1".into(), index, point: top };
    let on_cloud = Hit::PointCloudPoint { cloud, cloud_name: "two".into(), index: 1, point: Vec3::new(10.0, 0.0, 0.0) };
    let takes = |h: &crate::scenario::Harness, hit: &Hit| candidate(&h.app, std::slice::from_ref(hit)).map(|(_, sel)| sel);
    let take = |h: &mut crate::scenario::Harness, hit: &Hit| {
        let sel = takes(h, hit).expect("taken");
        dialog_pick(&mut h.app, hit, sel);
        h.frames(2);
    };
    let faces = |h: &crate::scenario::Harness| {
        assert!(moving_faces(h.app.dialog.as_ref().unwrap()), "Faces is Transform Face's dialog");
        assert!(picks(h).is_empty(), "it starts with no face");
        assert!(matches!(takes(h, &on_face), Some(Sel::Face { .. })));
        assert_eq!(takes(h, &on_cloud), None, "a cloud is not picked while faces move");
        assert!(!moves_cloud(&h.app, cloud) && cloud_preview(&h.app, cloud).is_none(), "the cloud is drawn where it is");
    };
    let point_clouds = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(d.kind, Kind::Move { .. }) && !d.extra.contains_key(FROM_MOVE), "Move/Copy's own dialog");
        assert_eq!((object(d), picks(h)), (OBJECT_CLOUDS, Vec::new()));
        assert_eq!(takes(h, &on_face), None, "neither a face nor its body is picked while clouds move");
        assert!(matches!(takes(h, &on_cloud), Some(Sel::PointCloudPoint { .. })));
    };
    let bodies = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(d.kind, Kind::Move { .. }) && !d.extra.contains_key(FROM_MOVE), "Move/Copy's own dialog");
        assert_eq!((object(d), picks(h)), (OBJECT_BODIES, Vec::new()));
        assert_eq!(takes(h, &on_face), Some(body("Body1")), "a face stands for its body");
        assert_eq!(takes(h, &on_cloud), None, "a cloud is not picked while bodies move");
    };

    h.app.start("solid.move");
    h.frames(2);
    choose_object(&mut h, "Faces");
    faces(&h);
    take(&mut h, &on_face);
    assert!(matches!(picks(&h)[..], [Sel::Face { .. }]));

    choose_object(&mut h, "Point Clouds");
    point_clouds(&h);
    take(&mut h, &on_cloud);
    type_x(&mut h, "15 mm");
    assert_eq!(command_ids(&h), ["pointcloud.edit"]);

    choose_object(&mut h, "Bodies");
    bodies(&h);
    take(&mut h, &on_face);
    assert_eq!(command_ids(&h), ["solid.move"]);

    choose_object(&mut h, "Point Clouds");
    point_clouds(&h);
    take(&mut h, &on_cloud);
    type_x(&mut h, "15 mm");
    assert!(moves_cloud(&h.app, cloud));

    choose_object(&mut h, "Faces");
    faces(&h);
    choose_object(&mut h, "Bodies");
    bodies(&h);
    assert!(is_identity(&cloud_placement(&h, cloud)), "nothing moved");
}

/// The view reaches as far as the moved cloud is drawn, so a cloud moved far is not cut off; its
/// points are not built again for the move, which the GPU makes once.
#[test]
fn the_view_reaches_a_moved_cloud_and_draws_it_moved_once() {
    let (mut h, cloud) = box_and_cloud("depth");
    open_on_cloud(&mut h.app, cloud);
    h.frames(2);
    assert!((crate::viewport::model_bounds(&h.app).max.x - 20.0).abs() < 1e-6);
    let still = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
    assert!(still[0].style.motion.is_none_or(|m| m[3][0] == 0.0));
    type_x(&mut h, "5000 mm");
    let bounds = crate::viewport::model_bounds(&h.app);
    assert!((bounds.max.x - 5010.0).abs() < 1e-6 && bounds.min.x.abs() < 1e-6, "{bounds:?}");
    let moved = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
    assert_eq!(moved[0].version, still[0].version, "the same points");
    assert_eq!(moved[0].style.motion.unwrap()[3][0], 5000.0);
}

/// Rotate's typed Pivot X, Y and Z are kept as numbers too, so one that names a parameter is
/// refused; a picked Pivot stands in for them.
#[test]
fn a_point_cloud_turns_about_a_typed_pivot_of_numbers_only() {
    let (mut h, cloud) = box_and_cloud("pivot");
    h.app.run("parameters.add", json!({"name": "travel", "expression": "40 mm"})).unwrap();
    let on = |index: usize, x: f64| Sel::PointCloudPoint { cloud, index, point: Vec3::new(x, 0.0, 0.0) };
    let z = Sel::Axis { name: "Z".into(), feature: None };
    for typed in [["travel", "", ""], ["", "travel", ""], ["1 mm", "2 mm", "travel / 2"], ["", "far = 3 mm", ""]] {
        let d = rotate_dialog(&mut h, vec![on(0, 0.0)], z.clone(), None, Some(typed), "90 deg");
        let refused = commands(&h.app, &d);
        assert!(refused.is_err(), "{typed:?}: {refused:?}");
    }
    let d = rotate_dialog(&mut h, vec![on(0, 0.0)], z.clone(), Some(on(1, 10.0)), Some(["travel", "", ""]), "90 deg");
    assert_eq!(commands(&h.app, &d).unwrap().len(), 1, "the picked Pivot is used, not the typed one");
    let d = rotate_dialog(&mut h, vec![on(0, 0.0)], z, None, Some(["40 mm", "", ""]), "90 deg");
    apply_rotate(&mut h, &d);
    let c = h.app.session.doc.point_clouds.iter().find(|c| c.id == cloud).unwrap();
    near(c.world_point(0).unwrap(), Vec3::new(40.0, -40.0, 0.0));
}
