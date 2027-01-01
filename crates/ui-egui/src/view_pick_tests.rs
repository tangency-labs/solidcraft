//! `view.pick` / `ui.pick` (#6304): pixels and rays answer with the geometry under them,
//! read-only, from both frames, section-aware.

use serde_json::json;

use cad_values::Vec3;
use solidcraft_viewport::Camera;

use crate::scenario::Harness;

/// A 10×10×10 box with an orthographic camera straight over its top face: the centre pixel
/// of a 960×600 model render looks down the +Z face at (5, 5, 10), 95 mm from the eye.
fn top_view() -> Harness {
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
    h.app.cam = Camera {
        target: Vec3::new(5.0, 5.0, 5.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 100.0,
        fov: 0.0,
        up: Default::default(),
        // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
        frame: None,
    };
    h
}

fn pick(h: &mut Harness, mut params: serde_json::Value) -> serde_json::Value {
    params.as_object_mut().unwrap().entry("frame").or_insert(json!("model"));
    let v = h.call("ui.pick", params);
    assert_eq!(v["ok"], true, "{v}");
    v["result"].clone()
}

/// The centre pixel of the top face answers with the exact face, point, normal and depth;
/// a pixel off the box answers with nothing.
#[test]
fn the_centre_pixel_of_a_box_hits_its_facing_face() {
    let mut h = top_view();
    let r = pick(&mut h, json!({"pixels": [[480, 300], [40, 40]]}));
    assert_eq!(r["frame"], "model");
    assert_eq!(r["camera"]["projection"], "orthographic");
    let hit = &r["hits"][0];
    assert!(hit["body"].is_string(), "{hit}");
    assert!(hit["face"].as_u64().is_some_and(|f| f < 6), "{hit}");
    let [x, y, z] = hit["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>().try_into().unwrap();
    assert!((x - 5.0).abs() < 1e-9 && (y - 5.0).abs() < 1e-9 && (z - 10.0).abs() < 1e-9, "{hit}");
    let n = hit["normal"].as_array().unwrap();
    assert!((n[2].as_f64().unwrap() - 1.0).abs() < 1e-9, "{hit}");
    assert!((hit["depth"].as_f64().unwrap() - 395.0).abs() < 1e-9, "orthographic depth runs from the ray origin, 4 distances ahead: {hit}");
    assert_eq!(r["hits"][1], serde_json::Value::Null);
}

#[test]
fn body_visual_style_lets_a_pick_through_a_wireframe_cover() {
    let mut h = top_view();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":1,"corner":[0,0,15],"operation":"new","body_name":"Cover"})).unwrap();
    let zoom_height = |h: &mut Harness| {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960., 600.));
        let proj = crate::viewport::projection(&h.app, rect);
        crate::viewport::surface_under(&mut h.app, &proj, rect.center()).unwrap().z
    };
    let ray = json!({"rays":[{"origin":[5,5,50],"dir":[0,0,-1]}]});
    let front = |h: &mut Harness| pick(h, ray.clone())["hits"][0]["point"][2].as_f64().unwrap();
    assert!((front(&mut h) - 16.).abs() < 1e-8);
    assert!((zoom_height(&mut h) - 16.).abs() < 1e-6);
    h.app.run("body.visual_style", json!({"body":"Cover","style":"wireframe"})).unwrap();
    assert!((front(&mut h) - 10.).abs() < 1e-8);
    assert!((zoom_height(&mut h) - 10.).abs() < 1e-6);
    h.app.run("view.body_styles", json!({"enabled":false})).unwrap();
    assert!((front(&mut h) - 16.).abs() < 1e-8);
    assert!((zoom_height(&mut h) - 16.).abs() < 1e-6);
}

#[test]
fn body_visual_style_picks_wire_edges_and_vertices_in_front_of_a_shaded_face() {
    let mut h = top_view();
    h.app.run("solid.box", json!({"length":6,"width":6,"height":1,"corner":[2,2,15],"operation":"new","body_name":"Cover"})).unwrap();
    h.app.run("body.visual_style", json!({"body":"Cover","style":"wireframe"})).unwrap();
    let proj = crate::viewport::projection(&h.app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960., 600.)));
    let px = |x, y| {
        let p = proj.to_screen(Vec3::new(x, y, 16.)).unwrap();
        [p.x, p.y]
    };
    let r = pick(&mut h, json!({"pixels":[px(2.,5.),px(2.,2.),px(5.,5.)],"width":960,"height":600}));
    let hits = &r["hits"];
    for i in [0, 1] {
        assert_eq!(hits[i]["body"], "Cover", "{hits}");
        assert!(hits[i]["face"].is_null());
    }
    assert!(hits[0]["edge"]["index"].is_number());
    assert!(hits[1]["vertex"]["point"].is_array());
    assert!((hits[2]["point"][2].as_f64().unwrap() - 10.).abs() < 1e-8);
}

/// Perspective and orthographic agree on the centre pixel's face and point.
#[test]
fn perspective_and_orthographic_agree_on_the_centre_pixel() {
    let mut h = top_view();
    let flat = pick(&mut h, json!({"pixels": [[480, 300]]}));
    h.app.cam.fov = 0.6;
    let round = pick(&mut h, json!({"pixels": [[480, 300]]}));
    assert_eq!(round["camera"]["projection"], "perspective");
    assert_eq!(round["hits"][0]["face"], flat["hits"][0]["face"]);
    let (a, b) = (round["hits"][0]["point"].as_array().unwrap(), flat["hits"][0]["point"].as_array().unwrap());
    for i in 0..3 {
        assert!((a[i].as_f64().unwrap() - b[i].as_f64().unwrap()).abs() < 1e-6, "{round} vs {flat}");
    }
}

/// A world ray answers without any pixel, and a zero direction is refused.
#[test]
fn world_rays_pick_without_a_pixel() {
    let mut h = top_view();
    let r = pick(&mut h, json!({"rays": [{"origin": [5.0, 5.0, 50.0], "dir": [0.0, 0.0, -1.0]}]}));
    assert!((r["hits"][0]["depth"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{}", r["hits"][0]);
    assert!((r["hits"][0]["point"][2].as_f64().unwrap() - 10.0).abs() < 1e-9);
    let v = h.call("ui.pick", json!({"rays": [{"origin": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 0.0]}]}));
    assert_eq!(v["ok"], false);
}

/// A hidden body answers with nothing, as the viewport does not show it.
#[test]
fn a_hidden_body_is_not_picked() {
    let mut h = top_view();
    let name = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
    h.app.session.visibility.hidden_bodies.push(name);
    let r = pick(&mut h, json!({"pixels": [[480, 300]]}));
    assert_eq!(r["hits"][0], serde_json::Value::Null);
}

/// A section hides the material its normal points at: over the removed half the pick
/// lands on the cut cap (or the far side), never on the removed face.
#[test]
fn a_section_pick_lands_on_the_cap_not_the_removed_face() {
    let mut h = top_view();
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}}));
    let r = pick(&mut h, json!({"pixels": [[480, 300]]}));
    let hit = &r["hits"][0];
    assert_eq!(hit["section_cap"], true, "{hit}");
    assert!(hit["face"].is_null(), "{hit}");
    assert!((hit["point"][2].as_f64().unwrap() - 5.0).abs() < 1e-9, "{hit}");
    assert!((hit["normal"][2].as_f64().unwrap() - 1.0).abs() < 1e-9, "{hit}");
    // Off the sectioned column (the plane cuts the whole box here, so a side pixel that
    // missed the box entirely still answers with nothing).
    assert_eq!(r["hits"].as_array().map(Vec::len), Some(1));
}

/// Looking down through two stacked boxes, the upper one hides the lower one's cap.
/// Cutting the upper box too gives its own plane as the nearest cap.
#[test]
fn section_pick_follows_the_front_bodys_own_planes() {
    let mut h = top_view();
    h.app.run("solid.box", json!({"body_name":"Cover","length":10,"width":10,"height":10,"corner":[0,0,12]})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":5,"scope":{"exclude":["Cover"]}})).unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960., 600.));
    let proj = crate::viewport::projection(&h.app, rect);
    let centre = json!({"pixels":[[480,300]]});
    let hit = &pick(&mut h, centre.clone())["hits"][0];
    assert_eq!(hit["body"], "Cover", "{hit}");
    assert!(hit["face"].is_u64(), "{hit}");
    assert_eq!(hit["point"][2].as_f64(), Some(22.0), "{hit}");
    // The lower cut must not hide the uncut cover's top edge in either picker.
    let near = proj.to_screen(Vec3::new(5.0, 0.2, 22.0)).unwrap();
    let edge = &pick(&mut h, json!({"pixels":[[near.x, near.y]]}))["hits"][0]["edge"];
    assert_eq!(edge["point"][2].as_f64(), Some(22.0), "{edge}");
    let hits = crate::viewport::pick(&h.app, &proj, near);
    assert!(hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::Edge { body, .. } if body == "Cover")), "{hits:?}");
    let anchor = crate::viewport::surface_under(&mut h.app, &proj, rect.center()).unwrap();
    assert!((anchor.z - 22.0).abs() < 1e-6, "the wheel anchors on the uncut cover: {anchor:?}");
    h.app.run("inspect.section", json!({"plane":"XY","at":17,"add":true,"scope":{"include":["Cover"]}})).unwrap();
    let hit = &pick(&mut h, centre)["hits"][0];
    assert_eq!(hit["body"], "Cover", "{hit}");
    assert_eq!(hit["section_plane"], 2, "{hit}");
    assert_eq!(hit["point"][2].as_f64(), Some(17.0), "{hit}");
    assert!(crate::viewport::surface_under(&mut h.app, &proj, rect.center()).is_none(), "the cap hides the back face");
    let cap = crate::view_pick::section_cap_point(&h.app, &proj, rect.center()).unwrap();
    assert!((cap.z - 17.0).abs() < 1e-6, "orbit uses the cover's own cut: {cap:?}");
}

/// All hits include the cut faces behind other bodies, at the entry of each body's own cut.
#[test]
fn all_picks_include_each_scoped_cap_behind_an_uncut_cover() {
    let mut h = top_view();
    let low = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
    for (name, z) in [("Middle", 12), ("Cover", 24)] {
        h.app.run("solid.box", json!({"body_name":name,"length":10,"width":10,"height":10,"corner":[0,0,z]})).unwrap();
    }
    h.app.run("inspect.section", json!({"plane":"XY","at":5,"scope":{"include":[low]}})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY","at":17,"add":true,"scope":{"include":["Middle"]}})).unwrap();
    let ray = json!([{"origin":[5,5,50],"dir":[0,0,-1]}]);
    let result = pick(&mut h, json!({"rays":ray,"all":true}));
    let rows = result["hits"][0].as_array().unwrap();
    assert_eq!(rows[0]["body"], "Cover");
    assert!(rows.windows(2).all(|pair| pair[0]["depth"].as_f64().unwrap() <= pair[1]["depth"].as_f64().unwrap()));
    let caps: Vec<_> = rows.iter().filter(|row| row["section_cap"] == true).collect();
    assert_eq!(caps.len(), 2, "{rows:?}");
    assert_eq!(caps[0]["body"], "Middle");
    assert_eq!(caps[0]["section_plane"], 2);
    assert_eq!(caps[0]["depth"].as_f64(), Some(33.0));
    assert_eq!(caps[1]["body"], low);
    assert_eq!(caps[1]["section_plane"], 1);
    assert_eq!(caps[1]["depth"].as_f64(), Some(45.0));
    assert_eq!(pick(&mut h, json!({"rays":ray}))["hits"][0]["body"], "Cover");
}

/// A sheet has no inside, so one crossed in the removed half is not a cut: the pick looks
/// through the section to the sheet behind it instead of stopping on a cap (#17177).
#[test]
fn a_section_pick_reaches_a_sheet_behind_a_sheet_in_the_removed_half() {
    let mut h = Harness::new();
    for (name, y) in [("W1", 5), ("W2", 8)] {
        h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0, y], [10, y]],"ids":[format!("{name}c")]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.call(
            "engine.execute",
            json!({"command": "surface.extrude", "params": {"sketch": name, "curves": [format!("{name}c")], "distance": 10, "body_name": name}}),
        );
    }
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}}));
    // Through W1 at z = 7 (removed), the cut plane at y = 7, then W2 at z = 4 (kept).
    let r = pick(&mut h, json!({"rays": [{"origin": [5, 0, 12], "dir": [0, 1, -1]}]}));
    let hit = &r["hits"][0];
    assert!(hit.get("section_cap").is_none(), "{hit}");
    assert_eq!(hit["body"], "W2", "{hit}");
    assert!((hit["point"][2].as_f64().unwrap() - 4.0).abs() < 1e-6, "{hit}");
}

/// Each plane of a section hides its own side (x > 5 and z > 5 here): a pick down through
/// the kept quarter lands on the second plane's cap and names it, one in from the side lands on
/// the first's, and one down past the first plane finds nothing, the material beyond it hidden
/// though the second keeps it.
#[test]
fn a_pick_names_the_section_plane_of_the_cap() {
    let mut h = top_view();
    for plane in [json!({"origin": [5, 0, 0], "normal": [1, 0, 0]}), json!({"origin": [0, 0, 5], "normal": [0, 0, 1]})] {
        h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": plane, "add": true}}));
    }
    let down = |x: f64| json!({"origin": [x, 5, 100], "dir": [0, 0, -1]});
    let side = json!({"origin": [100, 5, 2.5], "dir": [-1, 0, 0]});
    let r = pick(&mut h, json!({"rays": [down(2.5), side, down(7.5)]}));
    let (top, from_side, beyond) = (&r["hits"][0], &r["hits"][1], &r["hits"][2]);
    assert_eq!((top["section_cap"].as_bool(), top["section_plane"].as_u64()), (Some(true), Some(2)), "{top}");
    assert!((top["point"][2].as_f64().unwrap() - 5.0).abs() < 1e-9, "{top}");
    assert_eq!((from_side["section_cap"].as_bool(), from_side["section_plane"].as_u64()), (Some(true), Some(1)), "{from_side}");
    assert!((from_side["point"][0].as_f64().unwrap() - 5.0).abs() < 1e-9, "{from_side}");
    assert!(beyond.is_null(), "material beyond the first plane is picked: {beyond}");
}

/// A frame member Ghost Frame Members draws see-through raises no cap where a section cuts it: a
/// pick goes through it, as it goes through its faces.
#[test]
fn a_section_through_a_ghosted_frame_member_raises_no_cap() {
    let mut h = Harness::new();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Rail"})),
        ("sketch.line", json!({"points": [[0, 0], [100, 0]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Rail", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}}));
    // Down through the tube's wall (y 17…20), cut at z = 5.
    let ray = json!({"rays": [{"origin": [50, 18.5, 50], "dir": [0, 0, -1]}]});
    assert_eq!(pick(&mut h, ray.clone())["hits"][0]["section_cap"], true);
    h.app.start("frame.member");
    if let Some(crate::dialogs::Kind::Frame(m)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        m.ghost = true;
    }
    let r = pick(&mut h, ray);
    assert!(r["hits"][0].get("section_cap").is_none(), "{r}");
}

/// A pixel near a silhouette edge reports that edge with its distance; a pixel in the
/// middle of the face reports none.
#[test]
fn edge_proximity_follows_the_pixel() {
    let mut h = top_view();
    // The front edge of the top face lies at y = 0: a pixel two points off it (0.2 mm at
    // this zoom is well inside 6 px) reports the edge.
    let near = pick(&mut h, json!({"pixels": [[480, 335.5]]}));
    assert!(near["hits"][0]["edge"].get("index").is_some(), "{}", near["hits"][0]);
    let middle = pick(&mut h, json!({"pixels": [[480, 300]]}));
    assert!(middle["hits"][0].get("edge").is_none(), "{}", middle["hits"][0]);
}

/// `ui.at` (world → screen) and `ui.pick` (screen → world) round-trip through the window.
#[test]
fn window_picks_round_trip_through_ui_at() {
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
    h.frames(60); // the first-body fit animates; the camera must hold still between the two calls
    let at = h.call("ui.at", json!({"world": [5.0, 5.0, 10.0]}));
    assert_eq!(at["ok"], true, "{at}");
    let xy = at["result"].as_array().unwrap();
    let r = pick(&mut h, json!({"frame": "window", "pixels": [[xy[0], xy[1]]]}));
    assert_eq!(r["frame"], "window");
    let hit = &r["hits"][0];
    let n = hit["normal"].as_array().unwrap();
    assert!((n[2].as_f64().unwrap() - 1.0).abs() < 1e-6, "the pick must land on the top face: {hit}");
    let p = hit["point"].as_array().unwrap();
    for (got, want) in p.iter().zip([5.0, 5.0, 10.0]) {
        assert!((got.as_f64().unwrap() - want).abs() < 1e-6, "{hit}");
    }
}

/// The same round-trip at a 2× HiDPI scale: window pixels are physical, so they double.
/// Driven through `control::handle` directly: a harness frame would reset the scale factor.
#[test]
fn window_picks_divide_physical_pixels_at_hidpi() {
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
    h.app.viewport.set_pixels_per_point(2.0);
    let at = raw_call(&mut h, "ui.at", json!({"world": [5.0, 5.0, 10.0]}));
    let xy = at["result"].as_array().unwrap();
    let doubled: Vec<f64> = xy.iter().map(|v| v.as_f64().unwrap() * 2.0).collect();
    let v = raw_call(&mut h, "ui.pick", json!({"frame": "window", "pixels": [doubled]}));
    assert_eq!(v["ok"], true, "{v}");
    let hit = &v["result"]["hits"][0];
    let n = hit["normal"].as_array().unwrap();
    assert!((n[2].as_f64().unwrap() - 1.0).abs() < 1e-6, "the HiDPI pick must land on the same face: {hit}");
}

/// One control request without the harness settling frames (which would reset the scale).
fn raw_call(h: &mut Harness, method: &str, params: serde_json::Value) -> serde_json::Value {
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(&mut h.app, &h.ctx, &req) {
        crate::control::Outcome::Done(v) => v,
        crate::control::Outcome::Screenshot { .. } | crate::control::Outcome::Deferred => json!({"ok": true}),
    }
}

/// The command is read-only: selection, camera, revision and undo stand exactly where they were.
#[test]
fn picking_changes_nothing() {
    let mut h = top_view();
    let (cam, undo, revision) = (h.app.cam, h.app.session.undo.len(), h.app.session.revision);
    let r = pick(&mut h, json!({"pixels": [[480, 300], [40, 40]], "rays": [{"origin": [5.0, 5.0, 50.0], "dir": [0.0, 0.0, -1.0]}]}));
    assert_eq!(r["hits"].as_array().map(Vec::len), Some(3));
    assert_eq!((h.app.cam.distance, h.app.cam.target.z), (cam.distance, cam.target.z));
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.revision, revision);
}

/// MCP reaches the command through `engine.execute` and `engine.batch` like any command.
#[test]
fn the_command_runs_through_execute_and_batch() {
    let mut h = top_view();
    let params = json!({"frame": "model", "pixels": [[480, 300]]});
    let v = h.call("engine.execute", json!({"command": "view.pick", "params": params}));
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["result"]["hits"][0]["face"].is_number(), "{v}");
    let v = h.call("engine.batch", json!({"commands": [{"command": "view.pick", "params": params}]}));
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["result"]["results"][0]["hits"][0]["face"].is_number(), "{v}");
}

/// `all` lists every body the ray meets, nearest first; the input cap is enforced.
#[test]
fn all_lists_the_faces_along_the_ray_and_the_cap_is_enforced() {
    let mut h = top_view();
    let r = pick(&mut h, json!({"pixels": [[480, 300]], "all": true}));
    let row = r["hits"][0].as_array().unwrap();
    assert_eq!(row.len(), 1, "one body under the ray: {r}");
    assert!(row[0]["face"].is_number());
    let pixels: Vec<Vec<f64>> = (0..1025).map(|i| vec![i as f64 % 960.0, 300.0]).collect();
    let v = h.call("ui.pick", json!({"pixels": pixels}));
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().is_some_and(|e| e.contains("1024")), "{v}");
}

/// The pointer over a section's cap picks nothing behind it (#6328): hovering the cut used to
/// pick the removed top face, whose highlighted outline then showed dimmed through the cap
/// wherever it ran behind it, so the cut looked see-through. Through the pocket the cut opens,
/// the pointer still finds the pocket's floor.
#[test]
fn the_mouse_picker_stops_at_a_section_cap() {
    use crate::viewport::{Hit, pick, pick_all, projection};
    let mut h = top_view();
    h.call(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 4, "width": 4, "height": 4, "corner": [3, 3, 6], "operation": "cut"}}),
    );
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 8], "normal": [0, 0, 1]}}}));
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let proj = projection(&h.app, rect);
    let faces = |hits: &[Hit]| hits.iter().filter(|x| matches!(x, Hit::Face { .. })).cloned().collect::<Vec<_>>();
    // Over the cut material, between the pocket and the box's side: no face, and no edge or
    // corner behind the cap.
    let solid = proj.to_screen(Vec3::new(1.5, 5.0, 8.0)).unwrap();
    let hits = pick(&h.app, &proj, solid);
    assert!(hits.iter().all(|x| !matches!(x, Hit::Face { .. } | Hit::Edge { .. } | Hit::Vertex { .. })), "{hits:?}");
    assert!(faces(&pick_all(&h.app, &proj, solid)).is_empty());
    // Over the pocket: its floor at z = 6, below the cut.
    let pocket = proj.to_screen(Vec3::new(5.0, 5.0, 8.0)).unwrap();
    match faces(&pick(&h.app, &proj, pocket)).first() {
        Some(Hit::Face { point, .. }) => assert!((point.z - 6.0).abs() < 1e-6, "{point:?}"),
        other => panic!("the pocket's floor: {other:?}"),
    }
    // Without the section, the box's top face answers there.
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"clear": true}}));
    match faces(&pick(&h.app, &proj, solid)).first() {
        Some(Hit::Face { point, .. }) => assert!((point.z - 10.0).abs() < 1e-6, "{point:?}"),
        other => panic!("the top face: {other:?}"),
    }
}

/// Orbit around the cursor, for a mouse drag and for the 3D mouse: with the pointer on a section's
/// cut face, the view turns around the point of the cut under the pointer. The mouse picker
/// answers no hit on the cut face, so the turn counted as one over empty space and went around
/// the middle of the bodies in view. Where the section plane crosses no material, nothing answers.
#[test]
fn the_point_to_orbit_around_on_a_section_cap_is_the_point_under_the_pointer() {
    use crate::prefs::{model_point_under, pivot_under};
    use crate::viewport::projection;
    let mut h = top_view();
    h.call(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 4, "width": 4, "height": 4, "corner": [3, 3, 6], "operation": "cut"}}),
    );
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 8], "normal": [0, 0, 1]}}}));
    let at = |p: Vec3, [x, y, z]: [f64; 3]| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6 && (p.z - z).abs() < 1e-6;
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let proj = projection(&h.app, rect);
    // Over the cut material, between the pocket and the box's side: the cut's point at z = 8,
    // not the middle of the box.
    let on_cut = Vec3::new(1.5, 5.0, 8.0);
    let pivot = pivot_under(&h.app, &proj, proj.to_screen(on_cut).unwrap());
    assert!(at(pivot, [1.5, 5.0, 8.0]), "{pivot:?}");
    // Over the pocket the cut opens: the pocket's floor at z = 6, as before.
    let floor = pivot_under(&h.app, &proj, proj.to_screen(Vec3::new(5.0, 5.0, 8.0)).unwrap());
    assert!(at(floor, [5.0, 5.0, 6.0]), "{floor:?}");
    // Beside the box the section plane cuts nothing: empty space, as before.
    let beside = proj.to_screen(Vec3::new(-2.0, 5.0, 8.0)).unwrap();
    assert!(rect.contains(beside), "{beside:?}");
    assert_eq!(model_point_under(&h.app, &proj, beside), None);
    // Without the section, the box's top face answers over the same spot.
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"clear": true}}));
    let top = pivot_under(&h.app, &proj, proj.to_screen(on_cut).unwrap());
    assert!(at(top, [1.5, 5.0, 10.0]), "{top:?}");
    // With another component active the box is drawn faded: its cut face answers all the same.
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 8], "normal": [0, 0, 1]}}}));
    h.call("engine.execute", json!({"command": "component.create", "params": {"name": "Other", "grounded": false}}));
    h.settle();
    let faded = pivot_under(&h.app, &proj, proj.to_screen(on_cut).unwrap());
    assert!(at(faded, [1.5, 5.0, 8.0]), "{faded:?}");
}

/// A closed profile lying on the section's own plane (#20638) stays pickable for a feature, and is
/// drawn where it is: the section's cut face does not take the pick, and the profile's fill is
/// not lifted off the plane, where the section would clip it or the cut face hide it.
#[test]
fn a_profile_on_the_section_plane_stays_pickable() {
    use crate::viewport::{Hit, lies_on_section, pick, projection};
    let mut h = top_view();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 5, "name": "Middle"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}}));
    h.app.start("solid.extrude");
    h.settle();
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let proj = projection(&h.app, rect);
    let inside = proj.to_screen(Vec3::new(5.0, 5.0, 5.0)).unwrap();
    assert!(matches!(pick(&h.app, &proj, inside).first(), Some(Hit::Profile { .. })), "{:?}", pick(&h.app, &proj, inside));
    assert!(lies_on_section(&h.app, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0)));
    assert!(lies_on_section(&h.app, Vec3::new(3.0, 4.0, 5.0), Vec3::new(0.0, 0.0, -1.0)));
    assert!(!lies_on_section(&h.app, Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 1.0)));
    assert!(!lies_on_section(&h.app, Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 0.0, 0.0)));
}

/// A sketch on a plane through a part: where the part's top face hides the lower half of the
/// rectangle, a click there still takes the profile into Extrude's Profiles, not the face in front
/// of it (before, only a click right beside the sketch's lines reached it). Select Other still
/// offers the face, nearest first.
#[test]
fn a_profile_hidden_by_a_face_is_still_the_profiles_pick() {
    use crate::viewport::{Hit, candidate, candidates, pick, projection};
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [30, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Upright"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [20, -5], "p1": [30, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Upright").unwrap().id;
    h.app.cam = Camera {
        target: Vec3::new(40.0, 25.0, 5.0),
        yaw: -std::f64::consts::FRAC_PI_4,
        pitch: 0.6,
        roll: 0.0,
        distance: 200.0,
        fov: 0.0,
        up: Default::default(),
        frame: None,
    };
    h.app.start("solid.extrude");
    h.settle();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items.clear();
    d.active = 0;
    h.frames(2);
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let proj = projection(&h.app, rect);
    // Inside the slab, under its top face: the face is nearer along the ray.
    let hidden = proj.to_screen(Vec3::new(30.0, 25.0, 5.0)).unwrap();
    let hits = pick(&h.app, &proj, hidden);
    assert!(matches!(hits.iter().find(|x| matches!(x, Hit::Face { .. } | Hit::Profile { .. })), Some(Hit::Face { .. })), "{hits:?}");
    assert_eq!(candidate(&h.app, &hits).map(|(_, s)| s), Some(Sel::Profile { sketch, index: 0 }), "{hits:?}");
    let all = candidates(&h.app, &crate::viewport::pick_all(&h.app, &proj, hidden));
    assert!(matches!(all.first(), Some((_, Sel::Face { .. }))), "{all:?}");
    // Off the profile, the face is the pick as before.
    let beside = proj.to_screen(Vec3::new(60.0, 25.0, 10.0)).unwrap();
    assert!(matches!(candidate(&h.app, &pick(&h.app, &proj, beside)), Some((_, Sel::Face { .. }))));
    // A profile that is not shown is not taken through the face: the face is the pick, whether the
    // Browser hides the sketch's profiles or the sketch's own Show Profile is off.
    h.app.session.visibility.hidden_profiles.push(sketch);
    h.frames(2);
    assert!(matches!(candidate(&h.app, &pick(&h.app, &proj, hidden)), Some((_, Sel::Face { .. }))));
    h.app.session.visibility.hidden_profiles.retain(|&s| s != sketch);
    h.app.run("sketch.options", json!({"sketch": sketch, "show_profile": false})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.active == 0), "Extrude stays open on its Profiles");
    assert!(matches!(candidate(&h.app, &pick(&h.app, &proj, hidden)), Some((_, Sel::Face { .. }))));
}

fn covered_sketch(cover_width: u32) -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Covered sketch"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Covered sketch").unwrap().id;
    h.app.run("solid.box", json!({"length":cover_width,"width":20,"height":10,"corner":[-10,-10,1],"body_name":"Cover"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    (h, sketch)
}

fn profile_dialog_over_a_covered_sketch(command: &str, cover_width: u32) -> (Harness, u64) {
    let (mut h, sketch) = covered_sketch(cover_width);
    h.step(&json!({"start":command})).unwrap();
    h.settle();
    let input = &h.app.dialog.as_ref().unwrap().inputs[0];
    if !input.items.is_empty() {
        let clear = format!("dialog:clear:{}", input.label);
        h.step(&json!({"click":{"handle":clear}})).unwrap();
    }
    (h, sketch)
}

fn covered_split_plate(cover_z: f64, cover_height: f64) -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":16,"width":12,"height":2,"corner":[-8,-6,-2],"body_name":"Plate"})).unwrap();
    h.app.run("solid.split_face", json!({"body":"Plate","faces":[[-4,2,0]],"plane":{"origin":[0,0,0],"normal":[1,0,0]}})).unwrap();
    h.app.run("solid.box", json!({"length":22,"width":18,"height":cover_height,"corner":[-11,-9,cover_z],"body_name":"Cover"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h
}

#[test]
fn a_covered_split_face_uses_the_plane_of_the_first_extrude_pick() {
    use crate::viewport::{Hit, build_highlight};
    use solidcraft_engine::Sel;

    let mut h = covered_split_plate(5.0, 2.0);
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.step(&json!({"move":{"world":[-4,2,0]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Face { body, .. }) if body == "Cover"));
    h.step(&json!({"hold":{"world":[-4,2,0]}})).unwrap();
    let menu = h.app.viewport.select_other.popup.as_ref().unwrap();
    let row = menu.rows.iter().position(|r| matches!(&r.sel, Sel::Face { body, point, .. } if body == "Plate" && point.z.abs() < 1e-6)).unwrap();
    h.step(&json!({"click":{"handle":format!("select_other:{row}")}})).unwrap();
    // Stay on the selected half, below the floating Distance field in Top view.
    h.step(&json!({"move":{"world":[-4.5,-3,0]}})).unwrap();
    assert!(
        matches!(&h.app.viewport.hover, Some(Hit::Face { body, .. }) if body == "Cover"),
        "over an already selected half the cover is still a target"
    );
    h.step(&json!({"move":{"world":[4,2,0]}})).unwrap();
    let Some(Hit::Face { body, index: right, point }) = h.app.viewport.hover.clone() else { panic!("a face under the pointer") };
    assert_eq!(body, "Plate");
    assert!(point.z.abs() < 1e-6);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().inputs[0].items[..], [Sel::Face { index, .. }] if *index != right));
    h.step(&json!({"click":{"world":[4,2,0]}})).unwrap();
    h.step(&json!({"move":{"world":[10,8,7]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Face { body, .. }) if body == "Cover"), "the overhang still offers To Object");
    let picks = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert_eq!(picks.len(), 2);
    assert!(matches!(&picks[1], Sel::Face { body, index, .. } if body == "Plate" && *index == right));
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "the selected split faces remain visible under the cover");
    h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    assert!(build_highlight(&h.app).merged().xray.is_empty());
}

#[test]
fn a_visible_sketch_establishes_the_plane_for_a_covered_split_face() {
    use crate::viewport::{Hit, build_highlight};

    let mut h = covered_split_plate(5.0, 2.0);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[-4,2],"radius":1})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    if !h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty() {
        h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    }
    h.step(&json!({"move":{"world":[4,2,0]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Face { body, point, .. }) if body == "Plate" && point.z.abs() < 1e-6));
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "the hover shows the hidden split face before the first click");
    h.step(&json!({"move":{"world":[-4,2,0]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Profile { .. })), "a shown sketch region retains pick priority");
}

#[test]
fn extrude_collects_a_second_sketch_region_through_the_cover_before_switching_to_object() {
    use crate::viewport::Hit;
    use solidcraft_engine::Sel;

    let mut h = covered_split_plate(5.0, 2.0);
    h.app.preferences.extrude_auto_to_object = true;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for x in [-13, 4] {
        h.app.run("sketch.circle.center", json!({"center":[x,2],"radius":1.5})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.settle();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    h.step(&json!({"click":{"world":[-12.7,2.25,0]}})).unwrap();
    let first = h.app.dialog.as_ref().unwrap().inputs[0].items[0].clone();
    assert!(matches!(first, Sel::Profile { .. }));
    // The covered region and one half of the split plate coincide. The sketch region wins.
    h.step(&json!({"move":{"world":[4.3,2.25,0]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Profile { .. })));
    h.step(&json!({"click":{"world":[4.3,2.25,0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(&d.inputs[0].items[..], [a, b @ Sel::Profile { .. }] if a == &first && a != b));
    // Beyond the plate and both circles, a click on the overhang is still a target.
    h.step(&json!({"click":{"world":[10,8,7]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items.len(), 2);
    assert!(d.inputs.iter().any(|i| i.label == "To Object" && matches!(&i.items[..], [Sel::Face { body, .. }] if body == "Cover")));
}

#[test]
fn a_shallow_cover_still_allows_coplanar_extrude_face_picks() {
    use crate::viewport::{Hit, build_highlight};

    let mut h = covered_split_plate(0.02, 0.03);
    h.app.run("sketch.create", json!({"plane":"XY","name":"On the plate"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[-4,2],"radius":1})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("On the plate").unwrap().id;
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    if !h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty() {
        h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    }
    let hover = |h: &Harness, name: &str, covered: bool| {
        assert!(matches!(&h.app.viewport.hover, Some(Hit::Face { body, .. }) if body == name), "{:?}", h.app.viewport.hover);
        assert_eq!(!build_highlight(&h.app).merged().xray.is_empty(), covered);
    };
    h.step(&json!({"move":{"world":[4,2,0]}})).unwrap();
    hover(&h, "Plate", true);

    h.app.run("sketch.options", json!({"sketch":sketch,"show_profile":false})).unwrap();
    h.frames(2);
    hover(&h, "Cover", false);
    h.app.run("sketch.options", json!({"sketch":sketch,"show_profile":true})).unwrap();
    h.frames(2);
    hover(&h, "Plate", true);

    h.app.run("browser.visibility", json!({"items":[sketch],"visible":false})).unwrap();
    h.frames(2);
    hover(&h, "Cover", false);
    h.app.run("browser.visibility", json!({"items":[sketch],"visible":true})).unwrap();
    h.frames(2);
    hover(&h, "Plate", true);

    h.app.run("browser.visibility", json!({"items":["Cover"],"visible":false})).unwrap();
    h.frames(2);
    hover(&h, "Plate", false);
}

#[test]
fn a_covered_profile_picked_in_select_other_stays_visible_before_extrude() {
    use crate::viewport::{Hit, build_highlight};
    use solidcraft_engine::Sel;

    let (mut h, sketch) = covered_sketch(20);
    let profile = Sel::Profile { sketch, index: 0 };
    h.step(&json!({"move":{"world":[2,2,0]}})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(Hit::Face { .. })), "normal hover stays on the cover");
    assert!(build_highlight(&h.app).merged().xray.is_empty());

    h.step(&json!({"hold":{"world":[2,2,0]}})).unwrap();
    let menu = h.app.viewport.select_other.popup.as_ref().unwrap();
    let row = menu.rows.iter().position(|row| row.sel == profile).unwrap();
    h.step(&json!({"click":{"handle":format!("select_other:{row}")}})).unwrap();
    assert!(h.app.viewport.select_other.popup.is_none());
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.selection.as_slice(), std::slice::from_ref(&profile));
    h.step(&json!({"move":{"world":[8,8,11]}})).unwrap();
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "the profile remains lit once Select Other closes");

    h.step(&json!({"start":"solid.extrude"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [profile]);
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "Extrude adopts the preselected profile and its highlight");
}

/// #36849: a body in front of a selected profile reads as in front: the fill is faint over the body
/// and whole where nothing covers it. The outline still shows through, as the sketch's curves do.
#[test]
fn a_selected_profiles_fill_is_faint_where_a_body_covers_it() {
    use crate::gpu::TRI_SIZE;
    use crate::viewport::build_highlight;
    use solidcraft_engine::Sel;

    /// The opacities of the triangles in `bytes`, one per vertex, all in the selection's colour.
    fn opacities(sc: &crate::gpu::GpuScene, bytes: &[u8]) -> Vec<u8> {
        let [r, g, b, _] = crate::viewport::c4(solidcraft_theme::Tokens::get().sel_profile);
        let colours = bytes.chunks(TRI_SIZE).map(|v| {
            let index = u32::from_le_bytes(v[24..28].try_into().unwrap());
            sc.palette.get(crate::gpu::PaletteIndex(index)).unwrap()
        });
        colours.map(|c| if c[..3] == [r, g, b] { c[3] } else { panic!("another colour: {c:?}") }).collect()
    }
    let (mut h, sketch) = covered_sketch(10);
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    h.frames(2);
    let lit = build_highlight(&h.app).merged();
    let (whole, faint) = (opacities(&lit, &lit.trans), opacities(&lit, &lit.xray));
    assert!(!whole.is_empty() && whole.len() == faint.len(), "the same fill, behind the body and through it");
    assert!(whole.iter().all(|a| *a == 255), "whole where nothing covers it");
    assert!(faint.iter().all(|a| (1..=80).contains(a)), "faint through the body: {faint:?}");
    assert!(!lit.overlay.is_empty(), "outlined through the body");

    // With no body on show nothing can cover it, and it is drawn once.
    h.app.run("browser.visibility", json!({"items":["Cover"],"visible":false})).unwrap();
    h.frames(2);
    let lit = build_highlight(&h.app).merged();
    assert!(lit.xray.is_empty());
    assert!(!lit.trans.is_empty());
}

#[test]
fn an_extrude_profile_only_hovers_through_the_cover_on_its_hidden_side() {
    use crate::viewport::{Hit, build_highlight, highlight_key};

    let (mut h, sketch) = profile_dialog_over_a_covered_sketch("solid.extrude", 10);
    let profile = Some(Hit::Profile { sketch, index: 0 });
    h.step(&json!({"move":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.viewport.hover, profile);
    assert!(build_highlight(&h.app).merged().xray.is_empty(), "the exposed side uses the usual profile highlight");
    let exposed_key = highlight_key(&h.app);

    h.step(&json!({"move":{"world":[-2,2,0]}})).unwrap();
    assert_eq!(h.app.viewport.hover, profile, "Extrude would pick the same profile through the cover");
    let highlighted = build_highlight(&h.app).merged();
    assert!(!highlighted.xray.is_empty(), "the profile under the pointer is filled through the cover");
    assert!(!highlighted.overlay.is_empty(), "the profile under the pointer is outlined through the cover");
    assert_ne!(highlight_key(&h.app), exposed_key, "the highlight changes even when the pointer stays on the same profile");

    h.step(&json!({"move":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.viewport.hover, profile);
    assert!(build_highlight(&h.app).merged().xray.is_empty(), "the through-cover mark clears on the exposed side of the same profile");
    h.step(&json!({"move":{"world":[-8,8,11]}})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(Hit::Face { .. })), "away from the profile the cover is the pick");
    assert!(build_highlight(&h.app).merged().xray.is_empty());

    h.app.run("sketch.options", json!({"sketch":sketch,"show_profile":false})).unwrap();
    h.step(&json!({"move":{"world":[-2,2,0]}})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(Hit::Face { .. })), "Show Profile off leaves the cover as the pick");
    assert!(build_highlight(&h.app).merged().xray.is_empty());
}

#[test]
fn a_picked_extrude_profile_stays_marked_through_a_body() {
    use crate::viewport::{Hit, build_highlight};
    use solidcraft_engine::Sel;

    let (mut h, sketch) = profile_dialog_over_a_covered_sketch("solid.extrude", 20);
    assert!(build_highlight(&h.app).merged().xray.is_empty());

    h.step(&json!({"click":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }]);
    assert!(h.app.session.selection.is_empty(), "the profile belongs to the pending Extrude");
    h.step(&json!({"move":{"world":[8,8,11]}})).unwrap();
    assert!(!matches!(h.app.viewport.hover, Some(Hit::Profile { .. })), "the pointer has left the chosen profile");
    let highlighted = build_highlight(&h.app).merged();
    assert!(!highlighted.xray.is_empty(), "the picked profile stays filled through the cover");
    assert!(!highlighted.overlay.is_empty(), "the picked profile stays outlined through the cover");

    h.step(&json!({"click":{"handle":"dialog:list_toggle:Profiles"}})).unwrap();
    h.step(&json!({"move":{"handle":"dialog:list:Profiles:0:remove"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, Some((0, Sel::Profile { sketch, index: 0 })));
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "hovering the picked profile's row keeps it marked through the cover");

    h.app.run("sketch.options", json!({"sketch":sketch,"show_profile":false})).unwrap();
    h.frames(2);
    assert!(build_highlight(&h.app).merged().xray.is_empty(), "Show Profile controls the through-cover highlight");
    h.app.run("sketch.options", json!({"sketch":sketch,"show_profile":true})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    assert!(build_highlight(&h.app).merged().xray.is_empty(), "clearing Profiles removes the highlight");
}

/// The row under the pointer in Profiles tells which profile it stands for (#18019): with no body
/// near, the previewed result covers the profile as a body would, so it is lit through that.
#[test]
fn a_profiles_row_lights_its_profile_through_the_preview() {
    use crate::viewport::build_highlight;
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    for x in [-20, 20] {
        h.app.run("sketch.circle.center", json!({"center": [x, 0], "radius": 8})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let both = [0, 1].map(|index| Sel::Profile { sketch, index });
    h.app.session.selection = both.to_vec();
    h.step(&json!({"start":"solid.extrude"})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, both);
    assert!(h.app.preview.active, "the extrude is previewed over its profiles");
    assert!(build_highlight(&h.app).merged().xray.is_empty(), "no row is under the pointer");

    h.step(&json!({"click":{"handle":"dialog:list_toggle:Profiles"}})).unwrap();
    let mut lit = Vec::new();
    for row in 0..2 {
        h.step(&json!({"move":{"handle":format!("dialog:list:Profiles:{row}:remove")}})).unwrap();
        lit.push(build_highlight(&h.app).merged().xray);
        assert!(!lit[row].is_empty(), "row {row} lights its profile through the preview");
    }
    assert_ne!(lit[0], lit[1], "each row lights its own profile");
}

#[test]
fn a_picked_revolve_profile_stays_marked_through_a_body() {
    use solidcraft_engine::Sel;

    let (mut h, sketch) = profile_dialog_over_a_covered_sketch("solid.revolve", 20);
    h.step(&json!({"click":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }]);
    h.step(&json!({"move":{"world":[8,8,11]}})).unwrap();
    assert!(!crate::viewport::build_highlight(&h.app).merged().xray.is_empty(), "Revolve keeps the picked profile lit while waiting for its axis");
}

fn assert_covered_profile_feedback(h: &mut Harness, sketch: u64) {
    use crate::viewport::{Hit, build_highlight};
    use solidcraft_engine::Sel;

    h.step(&json!({"move":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.viewport.hover, Some(Hit::Profile { sketch, index: 0 }));
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "the profile under the pointer is lit through the cover");

    h.step(&json!({"click":{"world":[2,2,0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }]);
    h.step(&json!({"move":{"world":[8,8,11]}})).unwrap();
    assert!(!matches!(h.app.viewport.hover, Some(Hit::Profile { .. })));
    assert!(!build_highlight(&h.app).merged().xray.is_empty(), "the picked profile stays lit through the cover");
}

#[test]
fn a_covered_surface_extrude_profile_is_visible_during_hover_and_selection() {
    let (mut h, sketch) = profile_dialog_over_a_covered_sketch("surface.extrude", 20);
    assert_covered_profile_feedback(&mut h, sketch);
}

#[test]
fn a_covered_thin_extrude_profile_is_visible_during_hover_and_selection() {
    let (mut h, sketch) = profile_dialog_over_a_covered_sketch("solid.extrude", 20);
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Profiles/Curves");
    assert_covered_profile_feedback(&mut h, sketch);
}

/// With a Section Analysis on, `view.pick` must not answer with edges or vertices in the
/// half the section removes: the mouse picker has skipped them since #6722, and an agent
/// must not get an answer the user cannot see (#10704).
#[test]
fn a_section_pick_skips_edges_and_vertices_in_the_removed_half() {
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}}));
    h.app.cam = Camera {
        target: Vec3::new(20.0, 15.0, 10.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 200.0,
        fov: 0.0,
        up: Default::default(),
        // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
        frame: None,
    };
    // Section XZ at 15 mm: keeps y 0..15, removes y 15..30.
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}}));
    // The same projection the model-frame pick builds, so a world point's pixel can be picked.
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(960.0, 600.0));
    let cam = h.app.cam;
    let proj = crate::viewport::Proj { cam, vp: cam.view_proj(960.0 / 600.0, crate::viewport::scene_radius(&h.app)), rect, bounds: None };
    let px = |p: [f64; 3]| {
        let sp = proj.to_screen(Vec3::new(p[0], p[1], p[2])).unwrap();
        json!([sp.x as f64, sp.y as f64])
    };
    // Top-view pixels on the removed half's top edge, corner, and mid-edge: nothing is drawn
    // there, so the pick answers with nothing (it used to return the edge, with `body: null`).
    for w in [[40.0, 25.0, 20.0], [40.0, 30.0, 20.0], [20.0, 30.0, 20.0]] {
        let r = pick(&mut h, json!({"pixels": [px(w)]}));
        assert_eq!(r["hits"][0], serde_json::Value::Null, "the removed half must pick nothing at {w:?}: {}", r["hits"][0]);
    }
    // The same pick on the kept half's edge (y < 15) still answers with that edge.
    let r = pick(&mut h, json!({"pixels": [px([40.0, 5.0, 20.0])]}));
    assert!(r["hits"][0]["edge"].get("index").is_some(), "the kept half's edge must still pick: {}", r["hits"][0]);
}

/// `view.pick` (pixels and rays) and interactive viewport picking find visible point-cloud points,
/// return exact world positions, respect filters, sections and solid occlusion, and feed
/// construction-point and Measure tools (#8933).
#[test]
fn point_cloud_points_pick_in_view_pick_viewport_and_construct_tools() {
    use solidcraft_engine::doc::point_cloud::{ColorBy, Colors, Column, Complex, Filter, Floats, Keep, On, PointCloud, Points};
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    // Three points on the z = 12 plane plus one point (index 0) on a back wall at z = 2 behind index 1.
    // Cloud origin is (10, 0, 0), so local (0, 0, 12) -> world (10, 0, 12).
    let one = solidcraft_engine::doc::ids::ObjectId::numbered(1);
    let cloud = PointCloud {
        id: one,
        name: "Scan".into(),
        file: "scan.ply".into(),
        origin: Vec3::new(10.0, 0.0, 0.0),
        points: Points::new(vec![0.0, 0.0, 2.0, 0.0, 0.0, 12.0, 10.0, 0.0, 12.0, 0.0, 10.0, 12.0].into()),
        colors: Colors::default(),
        source_points: 4,
        units: "mm".into(),
        up: Default::default(),
        transform: solidcraft_engine::doc::IDENTITY,
        point_size: 4.0,
        color_by: ColorBy::File,
        color: None,
        height_range: None,
        visible: true,
        complex: Complex {
            columns: vec![Column { name: "score".into(), on: On::Point, integer: false, values: Floats(vec![1.0, 0.8, 0.9, 0.9].into()) }],
            ..Default::default()
        },
        color_property: None,
        filters: Vec::new(),
        source: String::new(),
        max_points: None,
    };
    h.app.session.doc_mut().point_clouds.push(cloud);
    h.app.cam = Camera {
        target: Vec3::new(15.0, 5.0, 6.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 100.0,
        fov: 0.0,
        up: Default::default(),
        // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
        frame: None,
    };
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(960.0, 600.0));
    let cam = h.app.cam;
    let proj = crate::viewport::Proj { cam, vp: cam.view_proj(960.0 / 600.0, crate::viewport::scene_radius(&h.app)), rect, bounds: None };
    let px = |p: Vec3| {
        let sp = proj.to_screen(p).unwrap();
        (sp, json!([sp.x as f64, sp.y as f64]))
    };

    // 1. Pixel pick over (10, 0, 12) chooses front point (index 1) over back wall (index 0 at z = 2).
    let (sp1, px1) = px(Vec3::new(10.0, 0.0, 12.0));
    let r = pick(&mut h, json!({"pixels": [px1], "clouds": true}));
    let hit = &r["hits"][0];
    assert_eq!(hit["cloud"], 1, "{hit}");
    assert_eq!(hit["cloud_name"], "Scan", "{hit}");
    assert_eq!(hit["point_index"], 1, "{hit}");
    assert!(hit["body"].is_null() && hit["face"].is_null(), "{hit}");
    assert!((hit["point"][0].as_f64().unwrap() - 10.0).abs() < 1e-9, "{hit}");
    assert!((hit["point"][2].as_f64().unwrap() - 12.0).abs() < 1e-9, "{hit}");

    // 1b. A call that does not ask for clouds keeps its earlier answer (nothing under the pixel);
    // `point_px` asks for them too.
    let r = pick(&mut h, json!({"pixels": [px1]}));
    assert_eq!(r["hits"][0], serde_json::Value::Null, "{r}");
    let r = pick(&mut h, json!({"pixels": [px1], "point_px": 8}));
    assert_eq!(r["hits"][0]["point_index"], 1, "{r}");

    // 2. Viewport interactive pick finds the same cloud point and accepts it in construct.point.vertex.
    let hits = crate::viewport::pick(&h.app, &proj, sp1);
    assert!(
        hits.iter().any(
            |x| matches!(x, crate::viewport::Hit::PointCloudPoint { cloud, index: 1, point, .. } if *cloud == one && point.dist(Vec3::new(10.0, 0.0, 12.0)) < 1e-9)
        ),
        "{hits:?}"
    );
    h.app.start("construct.point.vertex");
    let picked = crate::viewport::candidate(&h.app, &hits).expect("construct.point.vertex accepts cloud points");
    assert!(matches!(picked.1, solidcraft_engine::Sel::PointCloudPoint { cloud, index: 1, .. } if cloud == one), "{picked:?}");
    let cref = crate::dialogs::construct_ref(&h.app, &picked.1).expect("construct_ref produces {point}");
    assert_eq!(cref, json!({"point": [10.0, 0.0, 12.0]}));
    h.app.dialog = None;

    // 2b. End-to-end `construct.plane.three_points` from three picked cloud points on z = 12.
    let mut plane_refs = Vec::new();
    for (world, want_idx) in [(Vec3::new(10.0, 0.0, 12.0), 1usize), (Vec3::new(20.0, 0.0, 12.0), 2), (Vec3::new(10.0, 10.0, 12.0), 3)] {
        let (sp, _) = px(world);
        let phits = crate::viewport::pick(&h.app, &proj, sp);
        h.app.start("construct.plane.three_points");
        let cand = crate::viewport::candidate(&h.app, &phits).expect("construct.plane.three_points accepts cloud points");
        assert!(matches!(cand.1, solidcraft_engine::Sel::PointCloudPoint { cloud, index, .. } if cloud == one && index == want_idx), "{cand:?}");
        plane_refs.push(crate::dialogs::construct_ref(&h.app, &cand.1).expect("construct_ref"));
        h.app.dialog = None;
    }
    let built = h.call(
        "engine.execute",
        json!({"command": "construct.plane.three_points", "params": {"a": plane_refs[0], "b": plane_refs[1], "c": plane_refs[2], "name": "ScanPlane"}}),
    );
    assert_eq!(built["ok"], true, "{built}");
    let planes = h.app.session.doc.features.iter().filter(|f| f.name == "ScanPlane").count();
    assert_eq!(planes, 1, "plane created from three picked cloud points");

    // 3. Filtering out score < 0.85 hides index 1 (0.8), so the same pixel now hits index 0 (1.0, z = 2).
    h.app.session.doc_mut().point_clouds[0].filters.push(Filter { property: "score".into(), keep: Keep::Range { range: [0.85, 1.0] } });
    let r = pick(&mut h, json!({"pixels": [px1], "clouds": true}));
    assert_eq!(r["hits"][0]["point_index"], 0, "{r}");
    assert!((r["hits"][0]["point"][2].as_f64().unwrap() - 2.0).abs() < 1e-9, "{r}");

    // 4. Section plane at z = 6 removes z > 6 (index 2 at (20, 0, 12) is clipped).
    h.app.session.doc_mut().point_clouds[0].filters.clear();
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [0, 0, 6], "normal": [0, 0, 1]}}}));
    let (_, px2) = px(Vec3::new(20.0, 0.0, 12.0));
    let r = pick(&mut h, json!({"pixels": [px2], "clouds": true}));
    assert_eq!(r["hits"][0], serde_json::Value::Null, "{r}");
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"clear": true}}));

    // 5. Solid body in front (z = 15..20) occludes index 1, while `all: true` lists body then cloud.
    h.call(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 6, "width": 6, "height": 5, "corner": [7, -3, 15], "body_name": "Cover"}}),
    );
    let r = pick(&mut h, json!({"pixels": [px1], "clouds": true}));
    assert_eq!(r["hits"][0]["body"], "Cover", "{r}");
    let r = pick(&mut h, json!({"pixels": [px1], "all": true, "clouds": true}));
    let list = r["hits"][0].as_array().unwrap();
    assert_eq!(list.len(), 2, "{r}");
    assert_eq!(list[0]["body"], "Cover", "{r}");
    assert_eq!(list[1]["cloud"], 1, "{r}");
}

/// #18508: a ball r 12.5 on the origin, cut through by a slot whose walls are x = ±7 and whose
/// roof is z = 4.5, seen from below. The ball's seam (its meridian at y = 0, x > 0) ends on the
/// +7 wall's rim at z = 12.5 − √(12.5² − 7²), splitting it into two record edges where the −7
/// rim is one edge. That point is inside one edge to the user, no vertex: neither rim offers a
/// vertex at its middle, the mouse or `view.pick`, and both keep theirs at the roof's corners,
/// y = ±√(12.5² − 7² − 8²).
#[test]
fn a_balls_seam_ending_on_a_rim_is_no_vertex_of_it() {
    use crate::viewport::{Hit, pick as mouse_pick, projection};
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    h.call("engine.execute", json!({"command": "solid.sphere", "params": {"center": [0, 0, 12.5], "radius": 12.5}}));
    let cut = json!({"corner": [-7, -30, -4.5], "length": 14, "width": 60, "height": 9, "operation": "cut"});
    h.call("engine.execute", json!({"command": "solid.box", "params": cut}));
    h.settle();
    h.app.cam = Camera {
        target: Vec3::new(0.0, 0.0, 5.0),
        yaw: 0.0,
        pitch: -std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 100.0,
        fov: 0.0,
        up: Default::default(),
        frame: None,
    };
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let proj = projection(&h.app, rect);
    let at = |x: f64, y: f64, z: f64| proj.to_screen(Vec3::new(x, y, z)).unwrap();
    let vertex = |hits: &[Hit]| hits.iter().find_map(|x| if let Hit::Vertex { point, .. } = x { Some(*point) } else { None });
    let (rim, corner) = (12.5 - (12.5f64 * 12.5 - 49.0).sqrt(), (12.5f64 * 12.5 - 49.0 - 64.0).sqrt());
    let px = |p: egui::Pos2| json!({"pixels": [[p.x, p.y]], "width": 600, "height": 600});
    for x in [7.0, -7.0] {
        let middle = at(x, 0.0, rim);
        assert_eq!(vertex(&mouse_pick(&h.app, &proj, middle)), None, "x = {x}: the rim's middle");
        assert!(mouse_pick(&h.app, &proj, middle).iter().any(|hit| matches!(hit, Hit::Edge { .. })), "x = {x}: the rim itself");
        let r = pick(&mut h, px(middle));
        assert!(r["hits"][0]["vertex"].is_null() && r["hits"][0]["edge"].get("index").is_some(), "x = {x}: {}", r["hits"][0]);
        let got = vertex(&mouse_pick(&h.app, &proj, at(x, corner, 4.5)));
        assert!(got.is_some_and(|p| p.dist(Vec3::new(x, corner, 4.5)) < 1e-6), "x = {x}: the corner, {got:?}");
    }
}

/// Seen along an edge, both its ends are drawn in one place: the corner picked is the one nearer the
/// eye, whichever the body's edges or the design's bodies list first. The pointer is just off the
/// outline, where no face hides the farther corner.
#[test]
fn of_two_corners_drawn_in_one_place_the_nearer_the_eye_is_picked() {
    use crate::viewport::{Hit, pick as mouse_pick, projection};
    use solidcraft_engine::geom::prelude::*;
    use std::f64::consts::{FRAC_PI_2, PI};
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let corner_at = |h: &Harness, corner: Vec3, middle: Vec3| {
        let proj = projection(&h.app, rect);
        let (at, middle) = (proj.to_screen(corner).unwrap(), proj.to_screen(middle).unwrap());
        match mouse_pick(&h.app, &proj, at + (at - middle).normalized() * 0.53).first() {
            Some(Hit::Vertex { point, .. }) => *point,
            other => panic!("the corner at {corner:?}: {other:?}"),
        }
    };

    // The box 0..10 from its six sides: `eye` points from the box to the eye.
    let mut h = top_view();
    let sides = [
        ([0.0, 0.0, 1.0], 0.0, FRAC_PI_2),
        ([0.0, 0.0, -1.0], 0.0, -FRAC_PI_2),
        ([1.0, 0.0, 0.0], -FRAC_PI_2, 0.0),
        ([-1.0, 0.0, 0.0], FRAC_PI_2, 0.0),
        ([0.0, 1.0, 0.0], PI, 0.0),
        ([0.0, -1.0, 0.0], 0.0, 0.0),
    ];
    let middle = Vec3::new(5.0, 5.0, 5.0);
    let corners: Vec<Vec3> = (0..8).map(|i| Vec3::new(f64::from(i & 1), f64::from((i >> 1) & 1), f64::from(i >> 2)) * 10.0).collect();
    for ([x, y, z], yaw, pitch) in sides {
        let eye = Vec3::new(x, y, z);
        (h.app.cam.yaw, h.app.cam.pitch) = (yaw, pitch);
        assert!(h.app.cam.back().dist(eye) < 1e-9, "the view from {eye:?}");
        for near in corners.iter().filter(|c| (**c - middle).dot(eye) > 0.0) {
            let got = corner_at(&h, *near, middle);
            assert!(got.dist(*near) < 1e-6, "seen from {eye:?}: {got:?}, not {near:?}");
        }
    }

    // A second box moved by 10 (1, 2, 2), seen along that direction: each corner of one is drawn
    // where the same corner of the other is. From either side the box in front has it.
    let shift = Vec3::new(10.0, 20.0, 20.0);
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [10, 20, 20]}}));
    h.settle();
    let (yaw, pitch) = (cad_geom::det::atan2(-1.0, -2.0), cad_geom::det::asin(2.0 / 3.0));
    for (yaw, pitch, front) in [(yaw, pitch, shift), (yaw + PI, -pitch, Vec3::ZERO)] {
        (h.app.cam.yaw, h.app.cam.pitch) = (yaw, pitch);
        assert!(h.app.cam.back().dot(front - (shift - front)) > 29.9, "the box in front is nearer the eye");
        // The first and the last corner are drawn inside the outline.
        for corner in &corners[1..7] {
            let near = *corner + front;
            let got = corner_at(&h, near, middle + front);
            assert!(got.dist(near) < 1e-6, "seen along the shift: {got:?}, not {near:?}");
        }
    }
}

/// A woken centre exactly under the pointer is picked, though another body's corner is drawn 0.03
/// points beside it.
#[test]
fn a_woken_centre_under_the_pointer_is_picked_before_a_corner_just_beside_it() {
    use crate::viewport::{Hit, pick as mouse_pick, projection};
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_engine::snap::{SnapKind, SnapPoint};
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let mut h = top_view();
    // The centre is of a second body, away from the first; it is awake from the last hover.
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [30, 30, 0]}}));
    h.settle();
    let other = h.app.session.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 2);
    h.app.start("construct.point.vertex");
    // The box's top corner (10, 10, 10) is drawn at the pointer's left; the centre lies beside it.
    let corner = Vec3::new(10.0, 10.0, 10.0);
    let proj = projection(&h.app, rect);
    let at = |p: Vec3| proj.to_screen(p).unwrap();
    let points_per_mm = at(corner + Vec3::X).distance(at(corner));
    let centre = corner + Vec3::X * (0.03 / f64::from(points_per_mm));
    let pointer = at(centre);
    let beside = pointer.distance(at(corner));
    assert!((0.02..0.04).contains(&beside), "the corner is {beside} points from the centre");
    let revision = h.app.session.revision;
    h.app.viewport.woken.revision = revision;
    h.app.viewport.woken.points = vec![SnapPoint { at: centre, kind: SnapKind::Centre, body: other }];
    match mouse_pick(&h.app, &proj, pointer).first() {
        Some(Hit::Vertex { point, .. }) => assert!(point.dist(centre) < 1e-9, "{point:?}, not the centre {centre:?}"),
        other => panic!("{other:?}"),
    }
}

/// #23999: a disabled placement's faces let a click through to an enabled part behind them, and
/// are picked as any face where nothing enabled is behind; its edges and vertices stay pickable in
/// front of the enabled part, so a sketch or a reference can snap to them. `view.pick` agrees.
#[test]
fn a_disabled_part_lets_clicks_through_its_faces_but_not_its_edges() {
    use crate::viewport::{Hit, pick as mouse_pick, projection};
    let mut h = top_view();
    // An 8 × 8 × 2 plate on top of the 10 mm box, overhanging its +X side from x = 10 to 14.
    let made = h.call("engine.execute", json!({"command": "component.create", "params": {"name": "Plate", "grounded": false}}));
    let plate = made["result"]["occurrence"].as_u64().unwrap();
    h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 8, "width": 8, "height": 2, "corner": [6, 1, 10]}}));
    h.call("engine.execute", json!({"command": "component.activate", "params": {"component": 0}}));
    h.settle();
    let plate_body = h.app.session.occurrence_bodies(&[plate], false).unwrap()[0].clone();
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0));
    let proj = projection(&h.app, rect);
    let at = |x: f64, y: f64, z: f64| proj.to_screen(Vec3::new(x, y, z)).unwrap();
    let face = |hits: &[Hit]| hits.iter().find_map(|x| if let Hit::Face { body, point, .. } = x { Some((body.clone(), point.z)) } else { None });
    let near_edge = |hits: &[Hit]| {
        hits.iter().find_map(|x| match x {
            Hit::Edge { body, .. } | Hit::Vertex { body, .. } => Some(body.clone()),
            _ => None,
        })
    };
    let over_box = at(8.0, 5.0, 12.0);
    let overhang = at(12.0, 5.0, 12.0);
    let (plate_face, box_face) = (face(&mouse_pick(&h.app, &proj, over_box)).unwrap(), face(&mouse_pick(&h.app, &proj, overhang)).unwrap());
    assert_eq!((plate_face.0.as_str(), plate_face.1), (plate_body.as_str(), 12.0), "enabled: the plate is on top");
    assert_eq!(box_face.0, plate_body);

    let r = h.call("engine.execute", json!({"command": "occurrence.enable", "params": {"paths": [[plate]], "enabled": false}}));
    assert_eq!(r["ok"], true, "{r}");
    h.settle();
    // Through the plate to the box's top face behind it.
    let (body, z) = face(&mouse_pick(&h.app, &proj, over_box)).unwrap();
    assert!(body != plate_body && (z - 10.0).abs() < 1e-6, "{body} at {z}");
    // Nothing enabled behind the overhang: the plate's own face, as if it were enabled.
    let (body, z) = face(&mouse_pick(&h.app, &proj, overhang)).unwrap();
    assert_eq!((body.as_str(), z), (plate_body.as_str(), 12.0));
    // Right over the plate's edge (x = 6) and corner (6, 1), above the box: the plate's.
    assert_eq!(near_edge(&mouse_pick(&h.app, &proj, at(6.0, 5.0, 12.0))).as_deref(), Some(plate_body.as_str()));
    match mouse_pick(&h.app, &proj, at(6.0, 1.0, 12.0)).first() {
        Some(Hit::Vertex { body, point }) => assert!(body == &plate_body && (point.z - 12.0).abs() < 1e-6, "{point:?}"),
        other => panic!("the plate's corner: {other:?}"),
    }
    // The box's own edge at x = 10, just past it under the overhang: the disabled plate in front
    // hides no enabled edge.
    let box_body = face(&mouse_pick(&h.app, &proj, over_box)).unwrap().0;
    assert_eq!(near_edge(&mouse_pick(&h.app, &proj, at(10.2, 5.0, 12.0))).as_deref(), Some(box_body.as_str()));
    // `view.pick` takes the same face along a ray.
    let r = pick(&mut h, json!({"rays": [{"origin": [8.0, 5.0, 50.0], "dir": [0.0, 0.0, -1.0]}]}));
    assert!(r["hits"][0]["body"] != json!(plate_body) && (r["hits"][0]["point"][2].as_f64().unwrap() - 10.0).abs() < 1e-9, "{}", r["hits"][0]);
    // And by pixel over the plate's edge above the box: just inside it, the plate's face carrying
    // that edge; right on its outline, the edge on its own.
    let px = |p: egui::Pos2| json!({"pixels": [[p.x, p.y]], "width": 600, "height": 600});
    for x in [6.1, 6.0] {
        let r = pick(&mut h, px(at(x, 5.0, 12.0)));
        assert!(r["hits"][0]["body"] == json!(plate_body) && r["hits"][0]["edge"].get("index").is_some(), "{x}: {}", r["hits"][0]);
    }

    // Enabled again: the plate is on top once more.
    h.call("engine.execute", json!({"command": "occurrence.enable", "params": {"paths": [[plate]], "enabled": true}}));
    h.settle();
    assert_eq!(face(&mouse_pick(&h.app, &proj, over_box)).unwrap().0, plate_body);
}

/// `bodies` picks among the named bodies only, as headless `view.pick` does (#24499): a ray over
/// two stacked boxes meets the lower one when only it is named, a name that is no body is
/// refused with the headless words, and an empty list meets no body.
#[test]
fn bodies_picks_among_the_named_bodies_only() {
    let mut h = Harness::new();
    let made = |h: &mut Harness, name: &str, z: f64| {
        let params = json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, z], "body_name": name, "operation": "new"});
        let v = h.call("engine.execute", json!({"command": "solid.box", "params": params}));
        assert_eq!(v["ok"], true, "{v}");
    };
    made(&mut h, "Low", 0.0);
    made(&mut h, "High", 20.0);
    let down = json!([{"origin": [5.0, 5.0, 50.0], "dir": [0.0, 0.0, -1.0]}]);
    let top = |r: &serde_json::Value| r["hits"][0]["point"][2].as_f64().unwrap_or(f64::NAN);

    let r = pick(&mut h, json!({"rays": down}));
    assert!(r["hits"][0]["body"] == "High" && (top(&r) - 30.0).abs() < 1e-9, "{r}");
    for only in [json!(["Low"]), json!("Low")] {
        let r = pick(&mut h, json!({"rays": down, "bodies": only}));
        assert!(r["hits"][0]["body"] == "Low" && (top(&r) - 10.0).abs() < 1e-9, "{only}: {r}");
    }
    let r = pick(&mut h, json!({"rays": down, "bodies": ["Low", "High"], "all": true}));
    let met: Vec<_> = r["hits"][0].as_array().map(|l| l.iter().map(|hit| hit["body"].clone()).collect()).unwrap_or_default();
    assert_eq!(met, vec![json!("High"), json!("Low")], "{r}");
    let r = pick(&mut h, json!({"rays": down, "bodies": []}));
    assert_eq!(r["hits"][0], serde_json::Value::Null, "{r}");
    let r = pick(&mut h, json!({"rays": down, "bodies": null}));
    assert_eq!(r["hits"][0]["body"], "High", "{r}");

    let v = h.call("ui.pick", json!({"frame": "model", "rays": down, "bodies": ["Lwo"]}));
    assert_eq!(v["ok"], false, "{v}");
    assert!(v.to_string().contains("no body `Lwo`"), "{v}");
    let v = h.call("ui.pick", json!({"frame": "model", "rays": down, "bodies": [3]}));
    assert_eq!(v["ok"], false, "{v}");
}

/// A weld's bead is drawn but is no body (#29046): a ray through it is not a pick of the bead,
/// it goes on to the part behind it, as the mouse picker does.
#[test]
fn a_ray_through_a_weld_bead_picks_the_part_behind_it() {
    let mut h = Harness::new();
    let run = |h: &mut Harness, command: &str, params: serde_json::Value| {
        let v = h.call("engine.execute", json!({"command": command, "params": params}));
        assert_eq!(v["ok"], true, "{v}");
        v["result"].clone()
    };
    run(&mut h, "solid.box", json!({"length":100,"width":100,"height":10,"corner":[0,0,0],"body_name":"Base"}));
    run(&mut h, "solid.box", json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"}));
    let picks = json!({"line":[{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]});
    run(&mut h, "weld.create", json!({"weld_type":"fillet","size":{"a":"4 mm"},"face":"flat","picks":picks}));
    // the bead (legs 4√2 in the corner, y 39.3 to 45 at the base's top) is drawn across the ray
    let drawn = crate::open_meshing::drawn_world(&h.app.session);
    let bead = drawn.body("W1 fillet 1").expect("the bead is drawn");
    assert!(crate::viewport::weld_bead(&h.app, bead));
    assert!(!crate::viewport::weld_bead(&h.app, drawn.body("Stem").unwrap()));
    // 1 mm over the base, along +y: through the bead, onto the stem's face at y = 45
    let r = pick(&mut h, json!({"rays": [{"origin": [50.0, 0.0, 11.0], "dir": [0.0, 1.0, 0.0]}]}));
    let hit = &r["hits"][0];
    assert_eq!(hit["body"], "Stem", "{hit}");
    assert!((hit["point"][1].as_f64().unwrap() - 45.0).abs() < 1e-6, "{hit}");
    // a hand-edited design whose weld shares the stem's feature id: the stem stays pickable
    let stem = drawn.body("Stem").unwrap().clone();
    std::sync::Arc::make_mut(&mut h.app.session.doc).welds[0].id = stem.feature;
    assert!(!crate::viewport::weld_bead(&h.app, &stem));
}
