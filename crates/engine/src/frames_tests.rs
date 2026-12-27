//! Components as frames: what a component holds moves with its occurrence, and picks in the
//! world land in the component's own frame (user bug #4).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

fn world_bbox(s: &Session, body: &str) -> (Vec3, Vec3) {
    let w = s.world_state().unwrap();
    let b = w.body(body).unwrap_or_else(|| panic!("no body {body}")).mesh().bounds();
    (b.min, b.max)
}

fn sketch_point_world(s: &mut Session, sketch: &str, point: &str) -> Vec3 {
    let si = run(s, "sketch.inspect", json!({ "sketch": sketch }));
    let p = si["points"].as_array().unwrap().iter().find(|p| p["id"] == point).unwrap()["world"].clone();
    Vec3::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap())
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// A component "Part" with a 30 x 20 x 10 block (sketch "Base" on XY, "Top" on its top face)
/// and a construction plane, moved 50 mm along X.
fn moved_part() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [15, 10, 10]}, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Shelf"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    s
}

/// (a) Sketches and construction planes move with their component's occurrence.
#[test]
fn sketches_and_planes_move_with_the_component() {
    let mut s = moved_part();
    let (lo, hi) = world_bbox(&s, "Body1");
    assert!(near(lo, Vec3::new(50.0, 0.0, 0.0)) && near(hi, Vec3::new(80.0, 20.0, 10.0)), "{lo:?} {hi:?}");
    assert!(near(sketch_point_world(&mut s, "Base", "p1"), Vec3::new(50.0, 0.0, 0.0)));
    let c = sketch_point_world(&mut s, "Top", "p1");
    assert!((c.z - 10.0).abs() < 1e-6 && c.x >= 50.0 - 1e-6, "{c:?}");
    let shelf = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Shelf").unwrap().2;
    assert!(near(shelf.origin, Vec3::new(50.0, 0.0, 25.0)), "{:?}", shelf.origin);
    // A turn about Z carries them too.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
    assert!(near(sketch_point_world(&mut s, "Base", "p3"), Vec3::new(30.0, 30.0, 0.0)), "{:?}", sketch_point_world(&mut s, "Base", "p3"));
}

/// (b) Picks on a moved component, given in the world, land on its geometry: fillet edges, a
/// sketch on a face, a hole, a shell; new geometry of the active component goes where asked.
#[test]
fn world_picks_map_into_the_component() {
    let mut s = moved_part();
    let v0 = volume(&mut s);
    assert!((v0 - 6000.0).abs() < 1e-6, "{v0}"); // 30 x 20 x 10
    // The edge along X at the top front: world (65, 0, 10).
    run(&mut s, "solid.fillet", json!({"edges": [[65, 0, 10]], "radius": 2}));
    let filleted = volume(&mut s);
    // A round of radius 2 along the 30 mm edge removes r²(1 − π/4) of section along its length.
    let round = 4.0 * (1.0 - std::f64::consts::PI / 4.0) * 30.0;
    assert!((v0 - filleted - round).abs() < 4e-7 * v0, "the fillet cut {} against {round}", v0 - filleted);
    // The modified face has no certified lineage; explicitly freeze its picked plane.
    // Its world pick still maps into the moved component exactly once.
    run(&mut s, "sketch.create", json!({"plane": {"face": [70, 10, 10],"fixed":true}, "name": "Pad"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": 2, "id": "PadCircle"}));
    let sketch = run(&mut s, "sketch.inspect", json!({"sketch": "Pad"}));
    let center = sketch["curves"].as_array().unwrap().iter().find(|c| c["id"] == "PadCircle").unwrap()["center"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    // A projected boundary's first point is an enumeration detail; check the circle
    // that was actually authored in the moved component's local sketch coordinates.
    let pad = sketch_point_world(&mut s, "Pad", &center);
    assert!(near(pad, Vec3::new(70.0, 10.0, 10.0)), "{pad:?}");
    let v1 = volume(&mut s);
    let h = run(&mut s, "solid.hole", json!({"position": [60, 10, 10], "diameter": 4, "depth": 5}));
    // A simple (flat-bottomed) hole: a cylinder of radius 2, 5 deep, clear of the round at y < 2.
    let bore = std::f64::consts::PI * 4.0 * 5.0;
    let v2 = volume(&mut s);
    assert!((v1 - v2 - bore).abs() < 4e-7 * v1, "the hole cut {} against {bore}: {h}", v1 - v2);
    // A box made at world (100, 0, 0) in the active (moved) component shows there.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new"}));
    let last = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let (lo, _) = world_bbox(&s, &last);
    assert!(near(lo, Vec3::new(100.0, 0.0, 0.0)), "{lo:?}");
}

/// (b) A box given both `corner` and `center`, in the world, in a component that is moved or
/// turned a quarter: the two are compared in one frame, so the box is made where asked when
/// they agree, and refused when they do not.
#[test]
fn a_box_given_by_corner_and_centre_maps_both_into_the_component() {
    let part = |motion: Value| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
        run(&mut s, "occurrence.move", motion);
        s
    };
    let moved = || part(json!({"occurrence": "Part:1", "translate": [0, 50, 0]}));
    let turned = || part(json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    for (mut s, width, centre) in [(moved(), 10.0, [5.0, 55.0, 5.0]), (turned(), 20.0, [5.0, 60.0, 5.0])] {
        let p = json!({"length": 10, "width": width, "height": 10, "corner": [0, 50, 0], "center": centre, "operation": "new", "body_name": "Both"});
        run(&mut s, "solid.box", p);
        let (lo, hi) = world_bbox(&s, "Both");
        assert!(near(lo, Vec3::new(0.0, 50.0, 0.0)) && near(hi, Vec3::new(10.0, 50.0 + width, 10.0)), "{lo:?} {hi:?}");
    }
    let mut s = moved();
    let p = json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "center": [9, 55, 5], "operation": "new"});
    let e = s.execute("solid.box", &p).unwrap_err().to_string();
    assert!(e.contains("corner") && e.contains("center"), "{e}");
}

/// (b) A loft's face sections picked on a moved component, in the world (#21216): the block's
/// top (z = 10) to the bottom of a block above it (z = 30), both 30 x 20, a prism 20 high.
#[test]
fn loft_face_sections_map_into_the_component() {
    let mut s = moved_part();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [50, 0, 30], "operation": "new", "body_name": "Lid"}));
    run(&mut s, "solid.loft", json!({"sections": [{"face": [65, 10, 10]}, {"face": [65, 10, 30], "body": "Lid"}], "body_name": "Neck"}));
    let (lo, hi) = world_bbox(&s, "Neck");
    assert!(near(lo, Vec3::new(50.0, 0.0, 10.0)) && near(hi, Vec3::new(80.0, 20.0, 30.0)), "{lo:?} {hi:?}");
    assert!((volume(&mut s) - 2.0 * 6000.0 - 12000.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// (b) A pasted instance's pick fillets the component (every instance).
#[test]
fn picks_on_an_instance_map_through_its_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [0, 40, 0]}));
    let v0 = volume(&mut s);
    // An edge of the second instance only (world y = 40).
    run(&mut s, "solid.fillet", json!({"edges": [[5, 40, 10]], "radius": 2}));
    let v1 = volume(&mut s);
    // Two 10 mm cubes; the round of radius 2 along one 10 mm edge of the component removes
    // r²(1 − π/4)·10 from every instance, the picked one and the other.
    assert!((v0 - 2000.0).abs() < 1e-6, "{v0}");
    let round = 4.0 * (1.0 - std::f64::consts::PI / 4.0) * 10.0;
    assert!((v0 - v1 - 2.0 * round).abs() < 4e-7 * v0, "{v0} {v1}");
}

/// (c) Moving a body into a moved component keeps it where it is in the world.
#[test]
fn moving_bodies_between_components_keeps_their_place() {
    let mut s = moved_part();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 40, 0], "body_name": "Loose"}));
    let before = world_bbox(&s, "Loose");
    run(&mut s, "component.move_bodies", json!({"bodies": ["Loose"], "component": "Part"}));
    let after = world_bbox(&s, "Loose");
    assert!(near(before.0, after.0) && near(before.1, after.1), "{before:?} {after:?}");
    // It moves with the component from now on, and a pick on it still lands.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10]}));
    let moved = world_bbox(&s, "Loose");
    assert!(near(moved.0, before.0 + Vec3::new(0.0, 0.0, 10.0)), "{moved:?}");
    let v0 = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[2, 40, 14]], "radius": 1}));
    assert!(volume(&mut s) < v0 - 0.1);
    // Back to the root: still in place.
    run(&mut s, "component.move_bodies", json!({"bodies": ["Loose"], "component": "root"}));
    let back = world_bbox(&s, "Loose");
    assert!(near(back.0, moved.0) && near(back.1, moved.1), "{back:?} {moved:?}");
}

/// (d) A sketch on a body's face follows the body when a Move feature moves it.
#[test]
fn sketch_on_a_face_follows_a_moved_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}, "name": "OnTop"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    // The move goes before the sketch in the timeline: the face the sketch is on moves up.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [0, 0, 15]}));
    run(&mut s, "timeline.roll_to", json!({}));
    let c = sketch_point_world(&mut s, "OnTop", "p1");
    assert!((c.z - 25.0).abs() < 1e-6, "{c:?}");
}

/// A 1 x 1 PNG for canvases.
fn png_1x1() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Canvases belong to the active component and move with its occurrence; one put on a moved
/// component's face from the root sits on the face (and stays the root's).
#[test]
fn canvases_move_with_their_component() {
    let mut s = moved_part();
    let part = s.active_component;
    assert_ne!(part, 0);
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png_1x1()), "plane": "XY", "name": "Plan"}));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [50, 0, 5]}, "b": {"point": [51, 0, 5]}, "c": {"point": [50, 1, 5]}, "name": "ImagePlane"}),
    );
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png_1x1()), "plane": "ImagePlane", "name": "OnPoints"}));
    // From the root, on the moved block's top face (world).
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png_1x1()), "plane": {"face": [65, 10, 10]}, "name": "Lid", "width": 10}));
    run(&mut s, "canvas.insert", json!({"path": crate::tests::image_file(&png_1x1()), "plane": "XZ", "name": "Root"}));
    let (vals, _) = s.doc.param_values();
    let world = |s: &Session, name: &str| {
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
        (c.component, s.doc.canvas_plane(&vals, c, &s.model.state()).unwrap())
    };
    let (c, p) = world(&s, "Plan");
    assert_eq!(c, part);
    assert!(near(p.origin, Vec3::new(50.0, 0.0, 0.0)), "{:?}", p.origin);
    assert!(near(world(&s, "OnPoints").1.origin, Vec3::new(50.0, 0.0, 5.0)));
    let (c, p) = world(&s, "Lid");
    assert_eq!(c, 0, "the active component's");
    let lid = s.doc.canvases.iter().find(|c| c.name == "Lid").unwrap();
    let centre = p.to_world(lid.center);
    assert!(near(centre, Vec3::new(65.0, 10.0, 10.0)), "{centre:?}");
    assert_eq!(world(&s, "Root").0, 0);
    // Moving the occurrence carries its canvases and the root canvas attached to its face.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 40, 0]}));
    let (vals, _) = s.doc.param_values();
    let plan = s.doc.canvases.iter().find(|c| c.name == "Plan").unwrap();
    assert!(near(s.doc.canvas_plane(&vals, plan, &s.model.state()).unwrap().origin, Vec3::new(50.0, 40.0, 0.0)));
    assert!(near(world(&s, "OnPoints").1.origin, Vec3::new(50.0, 40.0, 5.0)));
    let lid = s.doc.canvases.iter().find(|c| c.name == "Lid").unwrap();
    let centre = s.doc.canvas_plane(&vals, lid, &s.model.state()).unwrap().to_world(lid.center);
    assert!(near(centre, Vec3::new(65.0, 50.0, 10.0)), "{centre:?}");
    let root = s.doc.canvases.iter().find(|c| c.name == "Root").unwrap();
    assert!(near(s.doc.canvas_plane(&vals, root, &s.model.state()).unwrap().origin, Vec3::ZERO));
    // The component survives a save and reopen.
    let back = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    assert_eq!(back.canvases, s.doc.canvases);
}

/// #27739: `canvas.insert` and `canvas.decal` take a world face pick on an activated moved or
/// repeated component just as `sketch.create` does, keeping the picked point (and `at`) in place.
#[test]
fn canvas_and_decal_on_activated_moved_components_face() {
    let mut s = moved_part();
    let part = s.active_component;
    assert_ne!(part, 0);
    let occ1 = s.doc.occurrence_of(part).unwrap().id;
    let top_face = s.model.state().body("Body1").unwrap().body.faces_within(Vec3::new(15.0, 10.0, 10.0), 1e-4).unwrap()[0].0;
    let pick = json!({"body": "Body1", "face": [65, 10, 10], "path": [occ1], "index": top_face});
    let img = || crate::tests::image_file(&png_1x1());

    run(&mut s, "canvas.insert", json!({"path": img(), "plane": pick.clone(), "name": "FaceCanvas", "width": 10}));
    let framed = run(
        &mut s,
        "canvas.insert",
        json!({"path": img(), "plane": {"face": [65, 10, 10]}, "at": [70, 14, 10], "name": "AtCanvas", "width": 10, "frame": true}),
    );
    assert!(framed["frame"]["sketch"].as_u64().is_some(), "framed canvas should anchor to a sketch: {framed}");
    run(
        &mut s,
        "canvas.insert",
        json!({"path": img(), "plane": {"origin": [50, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "FixedCanvas", "width": 10}),
    );
    run(&mut s, "canvas.decal", json!({"path": img(), "face": pick, "name": "PickDecal", "width": 10}));
    run(&mut s, "canvas.decal", json!({"path": img(), "face": [65, 10, 10], "at": [62, 6, 10], "name": "AtDecal", "width": 10}));

    let world_center = |s: &Session, name: &str| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
        let p = s.doc.canvas_plane(&vals, c, &s.model.state()).unwrap();
        (c.component, p.origin, p.to_world(c.center))
    };

    for (name, expected) in [
        ("FaceCanvas", Vec3::new(65.0, 10.0, 10.0)),
        ("AtCanvas", Vec3::new(70.0, 14.0, 10.0)),
        ("PickDecal", Vec3::new(65.0, 10.0, 10.0)),
        ("AtDecal", Vec3::new(62.0, 6.0, 10.0)),
    ] {
        let (comp, _, center) = world_center(&s, name);
        assert_eq!(comp, part, "{name}");
        assert!(near(center, expected), "{name}: {center:?} vs {expected:?}");
    }
    let (comp, origin, _) = world_center(&s, "FixedCanvas");
    assert_eq!(comp, part);
    assert!(near(origin, Vec3::new(50.0, 0.0, 10.0)), "FixedCanvas origin: {origin:?}");

    // Moving the occurrence carries its face-attached canvases and decals with it.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 40, 0]}));
    for (name, expected) in [
        ("FaceCanvas", Vec3::new(65.0, 50.0, 10.0)),
        ("AtCanvas", Vec3::new(70.0, 54.0, 10.0)),
        ("PickDecal", Vec3::new(65.0, 50.0, 10.0)),
        ("AtDecal", Vec3::new(62.0, 46.0, 10.0)),
    ] {
        let (_, _, center) = world_center(&s, name);
        assert!(near(center, expected), "{name} after move: {center:?} vs {expected:?}");
    }

    // A second moved & rotated occurrence of the same component, activated at its own path.
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occ2 = run(&mut s, "occurrence.copy", json!({"component": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": occ2, "space": "world", "translate": [0, 100, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ2, "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 100, 0]}));
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": occ2, "path": [occ2]}));
    let frame2 = s.active_component_frame();
    let world_pick = solidcraft_doc::apply_point(&frame2, Vec3::new(15.0, 10.0, 10.0));
    let body2 = s.doc.world_body_name(&s.model.state(), "Body1", part, &[occ2]);
    let pick2 = json!({
        "body": body2,
        "face": [world_pick.x, world_pick.y, world_pick.z],
        "path": [occ2],
        "index": top_face,
    });
    run(&mut s, "canvas.insert", json!({"path": img(), "plane": pick2.clone(), "name": "CopyCanvas", "width": 10}));
    run(&mut s, "canvas.decal", json!({"path": img(), "face": pick2, "name": "CopyDecal", "width": 10}));
    let (vals, _) = s.doc.param_values();
    for name in ["CopyCanvas", "CopyDecal"] {
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
        assert_eq!(c.component, part, "{name}");
        let local = s.doc.canvas_plane_local(&vals, c, &s.model.state()).unwrap();
        let on_occ2 = solidcraft_doc::apply_point(&frame2, local.to_world(c.center));
        assert!(near(on_occ2, world_pick), "{name}: {on_occ2:?} vs {world_pick:?}");
    }
}

/// World points of a sketch's curves' points (sorted).
fn sketch_world_points(s: &mut Session, sketch: &str) -> Vec<Vec3> {
    let si = run(s, "sketch.inspect", json!({ "sketch": sketch }));
    si["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let w = &p["world"];
            Vec3::new(w[0].as_f64().unwrap(), w[1].as_f64().unwrap(), w[2].as_f64().unwrap())
        })
        .collect()
}

/// A block "C" (40 x 30 x 20) in its own component, the root active again.
fn block_in_component() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "C", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

#[test]
fn move_expression_distances_follow_world_axes_in_a_turned_component() {
    for translate in [json!([0, -4, 0]), json!(["0 mm", "-4 mm", "0 mm"]), json!([0, "-4", 0])] {
        let mut s = block_in_component();
        run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "axis": [1, 0, 0], "angle": "90 deg", "translate": [50, 10, 20]}));
        let before = world_bbox(&s, "Body1");
        run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": translate}));
        let after = world_bbox(&s, "Body1");
        let shift = Vec3::new(0.0, -4.0, 0.0);
        assert!(near(after.0, before.0 + shift) && near(after.1, before.1 + shift), "{translate}: {before:?} -> {after:?}");
        assert!((volume(&mut s) - 24_000.0).abs() < 1e-6);
    }
}

#[test]
fn transform_face_uses_the_picked_components_frame_on_create_and_redefine() {
    let mut s = block_in_component();
    run(&mut s, "occurrence.move", json!({"occurrence":"C:1","axis":[1,0,0],"angle":"90 deg","translate":[50,10,20],"capture":true}));
    run(&mut s, "solid.box", json!({"corner":[95,0,20],"length":10,"width":10,"height":10,"operation":"new","body_name":"Neighbour"}));
    run(&mut s, "parameters.add", json!({"name":"travel","expression":"2 mm"}));
    let (lo, hi) = world_bbox(&s, "Body1");
    let other = world_bbox(&s, "Neighbour");
    let st = s.model.state();
    let b = st.body("Body1").unwrap();
    let local_top = b.body.face_at_point(Vec3::new(20., 30., 10.)).unwrap().unwrap();
    let name = &solidcraft_doc::naming::face_names(b)[local_top];
    let cmd = "solid.transform_face";
    run(&mut s, cmd, json!({"face":name,"translate":[0,0,"travel"],"name":"Raise"}));
    let check = |s: &Session, rise| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let after = world_bbox(s, "Body1");
        assert!(near(after.0, lo) && near(after.1, hi + Vec3::Z * rise), "{after:?} vs {lo:?} {hi:?}+{rise}");
        assert_eq!(world_bbox(s, "Neighbour"), other);
    };
    check(&s, 2.);
    let world_pick = [(lo.x + hi.x) / 2., (lo.y + hi.y) / 2., hi.z];
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Raise","command":cmd,"params":{"face":world_pick,"body":"Body1","translate":[0,0,"2 * travel"]}}),
    );
    check(&s, 4.);
    run(&mut s, "parameters.change", json!({"name":"travel","expression":"3 mm"}));
    check(&s, 6.);
}

#[test]
fn move_expression_distances_keep_parameters_through_rebuild_and_reopen() {
    for copy in [false, true] {
        let mut s = block_in_component();
        run(&mut s, "parameters.add", json!({"name": "travel", "expression": "4 mm"}));
        // An oblique turn mixes all three coordinates; the placement's translation must
        // never contribute to the displacement vector.
        run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "axis": [1, 2, 3], "angle": "37 deg", "translate": [50, 10, 20]}));
        run(&mut s, "component.activate", json!({"component": "C"}));
        let before = world_bbox(&s, "Body1");
        run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [2, "-travel", "1 cm"], "copy": copy}));
        let moved = s.model.state().bodies.last().unwrap().name.clone();
        let assert_shift = |s: &Session, travel: f64| {
            let after = world_bbox(s, &moved);
            let shift = Vec3::new(2.0, -travel, 10.0);
            assert!(near(after.0, before.0 + shift) && near(after.1, before.1 + shift), "copy={copy}, travel={travel}: {before:?} -> {after:?}");
            if copy {
                let original = world_bbox(s, "Body1");
                assert!(near(original.0, before.0) && near(original.1, before.1));
            }
        };
        assert_shift(&s, 4.0);
        run(&mut s, "parameters.change", json!({"name": "travel", "expression": "8 mm"}));
        assert_shift(&s, 8.0);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_shift(&reopened, 8.0);
        run(&mut reopened, "parameters.change", json!({"name": "travel", "expression": "12 mm"}));
        assert_shift(&reopened, 12.0);
        assert!((volume(&mut reopened) - if copy { 48_000.0 } else { 24_000.0 }).abs() < 1e-6);
    }
}

/// One `solid.move` of bodies placed in differently turned frames (a block in the root and a
/// screw inserted lying down) moves and turns each of them in the world, whichever is listed
/// first (#9660).
#[test]
fn one_move_of_bodies_in_differently_turned_frames_moves_each_in_the_world() {
    let corners = |(lo, hi): (Vec3, Vec3)| {
        let mut out = Vec::new();
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    out.push(Vec3::new(x, y, z));
                }
            }
        }
        out
    };
    let bounds = |points: Vec<Vec3>| {
        let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in points {
            lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        (lo, hi)
    };
    let close = |a: (Vec3, Vec3), b: (Vec3, Vec3)| a.0.dist(b.0) < 1e-4 && a.1.dist(b.1) < 1e-4;
    // The quarter turn is about the world z axis, which passes through the screw's own origin
    // (where it was inserted): a Move feature turns about that origin.
    let moves: [(Value, &dyn Fn(Vec3) -> Vec3); 3] = [
        (json!({"translate": [0, 0, 3]}), &|p| p + Vec3::new(0.0, 0.0, 3.0)),
        (json!({"translate": [0, "2 mm", 0]}), &|p| p + Vec3::new(0.0, 2.0, 0.0)),
        (json!({"axis": [0, 0, 1], "angle": "90 deg"}), &|p| Vec3::new(-p.y, p.x, p.z)),
    ];
    for direction in [[1, 0, 0], [0, 0, -1], [0, 1, 0]] {
        for order in [["Block", "Body1"], ["Body1", "Block"]] {
            for (params, expected) in &moves {
                let mut s = Session::default();
                run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
                let screw = json!({"family": "socket_head_cap_screw", "size": "M3", "length": 12, "point": [0, 0, 10], "direction": direction, "name": "screw"});
                run(&mut s, "parts.insert", screw);
                let before: Vec<_> = order.iter().map(|b| world_bbox(&s, b)).collect();
                let mut p = params.clone();
                p["bodies"] = json!(order);
                run(&mut s, "solid.move", p.clone());
                for (body, was) in order.iter().zip(&before) {
                    let want = bounds(corners(*was).into_iter().map(expected).collect());
                    let got = world_bbox(&s, body);
                    assert!(close(got, want), "{body} after {p} (screw along {direction:?}): {got:?}, want {want:?}");
                }
                // One step: a single undo puts both back.
                run(&mut s, "edit.undo", json!({}));
                for (body, was) in order.iter().zip(&before) {
                    assert!(close(world_bbox(&s, body), *was), "{body} after undoing {p}");
                }
            }
        }
    }
}

/// A move split into one feature per frame names, in its reply, the feature its `feature` gives.
#[test]
fn a_move_split_by_frame_replies_with_its_first_features_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    let screw = json!({"family": "socket_head_cap_screw", "size": "M3", "length": 12, "point": [0, 0, 10], "direction": [1, 0, 0], "name": "screw"});
    run(&mut s, "parts.insert", screw);
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Block", "Body1"], "translate": [0, 0, 3]}));
    let features = reply["features"].as_array().cloned().unwrap_or_default();
    assert_eq!(features.len(), 2, "{reply}");
    let first = features[0].as_u64().unwrap();
    assert_eq!(reply["feature"], first, "{reply}");
    assert_eq!(reply["name"].as_str(), s.doc.feature(first).map(|f| f.name.as_str()), "{reply}");
}

/// A Move turning a part's block 10 deg about one of its top edges picked where the part is shown
/// (#17974's turn), with the part, the root or another component active, the moves captured or
/// not: the block turns about that edge, as it does in the part left where it was. With the root
/// or another component active, the edge was found in the Move's own frame and the block turned
/// about that place in its own frame, so it ended up turned about a line off to the side.
#[test]
fn a_move_about_an_edge_of_a_moved_and_turned_part_turns_about_that_edge() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    };
    let turn = |frame: &solidcraft_doc::Mat| {
        let y = solidcraft_doc::apply_vector(frame, Vec3::Y);
        json!({"bodies": ["Block"], "origin": shown(frame, 40.0, 0.0, 10.0), "axis": [y.x, y.y, y.z], "angle": "10 deg",
            "about": {"edge": shown(frame, 40.0, 15.0, 10.0), "body": "Block"}})
    };
    let (mut flat, frame) = turned_part(block, false, (Active::Part, true));
    run(&mut flat, "solid.move", turn(&frame));
    let want = own_bounds(&flat, "Block");
    // Turned about the edge at x = 40, z = 10, the block's far top edge lifts 40 sin 10 deg.
    assert!((want.1.z - (10.0 + 40.0 * cad_geom::det::sin(10f64.to_radians()))).abs() < 1e-6, "{want:?}");
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(block, true, placing);
        let reply = run(&mut s, "solid.move", turn(&frame));
        let r = s.model.result(reply["feature"].as_u64().unwrap()).unwrap();
        assert_eq!((r.error.clone(), r.warning.clone()), (None, None), "{placing:?}");
        let got = own_bounds(&s, "Block");
        assert!(near(got.0, want.0) && near(got.1, want.1), "{placing:?}: {got:?}, want {want:?}");
    }
}

/// A design saved by 0.62.0 with that Move, made with the root active, kept the block turned about
/// the edge as found in the root's frame. Opened by a build that evaluates as the one that saved
/// it (its saved model is checked by fingerprint, `Model::adopt`), the Move is made again rather
/// than its saved result taken: the block is turned about the edge, as with the part active.
#[test]
fn a_saved_move_about_an_edge_of_a_moved_part_is_made_again_on_open() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    };
    let (mut flat, frame) = turned_part(block, false, (Active::Part, true));
    let y = solidcraft_doc::apply_vector(&frame, Vec3::Y);
    run(
        &mut flat,
        "solid.move",
        json!({"bodies": ["Block"], "origin": shown(&frame, 40.0, 0.0, 10.0), "axis": [y.x, y.y, y.z], "angle": "10 deg",
        "about": {"edge": shown(&frame, 40.0, 15.0, 10.0), "body": "Block"}}),
    );
    let want = own_bounds(&flat, "Block");
    let bytes = include_bytes!("tests/fixtures/move-about-edge-of-moved-part-0.62.0.sc");
    let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes[..])).unwrap();
    let (saved, _) = reader.geometry_any_build().unwrap();
    let doc = reader.read_document().unwrap();
    let s = Session::opened(doc, Some(&saved));
    let got = own_bounds(&s, "Block");
    assert!(near(got.0, want.0) && near(got.1, want.1), "opened: {got:?}, want {want:?}");
}

/// Edit Feature passes a primitive's placement through as saved, so changing the radius of
/// Leaf B's rod in the Hinge Assembly leaves the leaf where it was (#2926).
#[test]
fn editing_a_primitive_in_a_turned_component_keeps_its_placement() {
    let sample = crate::sample::samples().into_iter().find(|x| x.name == "Hinge Assembly").unwrap();
    let mut s = Session::default();
    s.run_script(&(sample.script)()).unwrap();
    let (plate_lo, plate_hi) = world_bbox(&s, "Body3");
    let (rod_lo, rod_hi) = world_bbox(&s, "Body4");
    // What the dialog sends: the saved definition, with the new radius.
    let definition = run(&mut s, "timeline.inspect", json!({"feature": "Cylinder2"}))["definition"].clone();
    let params = json!({"base": definition["base"], "axis": definition["axis"], "radius": "6", "height": "40", "operation": "new_body"});
    run(&mut s, "timeline.redefine", json!({"feature": "Cylinder2", "command": "solid.cylinder", "params": params}));
    let after = run(&mut s, "timeline.inspect", json!({"feature": "Cylinder2"}))["definition"].clone();
    assert_eq!((&after["base"], &after["axis"]), (&definition["base"], &definition["axis"]));
    let (lo, hi) = world_bbox(&s, "Body3");
    assert!(near(lo, plate_lo) && near(hi, plate_hi), "the leaf moved: {lo:?} {hi:?}");
    // The rod grows about its own axis (its mesh is faceted, so its size is close, not exact).
    let (lo, hi) = world_bbox(&s, "Body4");
    assert!(((lo + hi) * 0.5).dist((rod_lo + rod_hi) * 0.5) < 1e-3, "the rod moved: {lo:?} {hi:?}");
    let (size, before) = (hi - lo, rod_hi - rod_lo);
    assert!((size.x - before.x).abs() < 1e-6 && (size.y - 12.0).abs() < 0.05 && (size.z - 12.0).abs() < 0.05, "{size:?}");
}

/// Edit Feature shows an explicit revolve axis with its origin evaluated; sending that back
/// untouched keeps the saved expressions, for a solid and a surface revolve alike.
#[test]
fn an_untouched_revolve_axis_keeps_its_origin_expressions_through_redefine() {
    for (command, name) in [("solid.revolve", "Turn"), ("surface.revolve", "Shell")] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
        run(&mut s, "sketch.create", json!({"name": "Profile", "plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let axis = json!({"origin": ["W / 2", 0, 0], "dir": [0, 1, 0]});
        let mut made = json!({"sketch": "Profile", "axis": axis, "angle": "90 deg", "name": name});
        if command == "solid.revolve" {
            made["operation"] = json!("new");
        }
        run(&mut s, command, made);
        // The origin's coordinates as text (a saved 0 may read back as 0 or 0.0).
        let saved = |s: &mut Session| -> Vec<String> {
            let axis = run(s, "timeline.inspect", json!({"feature": name}))["definition"]["axis"].clone();
            axis["origin"].as_array().unwrap().iter().map(|c| c.as_f64().map_or_else(|| c.as_str().unwrap().to_string(), |x| x.to_string())).collect()
        };
        let original = saved(&mut s);
        assert_eq!(original, ["W / 2", "0", "0"]);
        // What the dialog sends back untouched: the origin as numbers.
        let mut params = json!({"sketch": "Profile", "axis": {"origin": [20.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0]}, "angle": "45 deg"});
        if command == "solid.revolve" {
            params["operation"] = json!("new");
        }
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": command, "params": params}));
        assert_eq!(saved(&mut s), original, "{command}");
        // Only the direction changed: the origin keeps its expressions.
        let mut turned = params.clone();
        turned["axis"]["dir"] = json!([0.0, -1.0, 0.0]);
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": command, "params": turned}));
        assert_eq!(saved(&mut s), original, "{command}");
        // A changed origin is taken as given.
        params["axis"]["origin"] = json!([21.0, 0.0, 0.0]);
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": command, "params": params}));
        assert_eq!(saved(&mut s), ["21", "0", "0"], "{command}");
    }
}

/// A surface revolve's `{origin, dir}` axis is a world axis in a moved or turned component, as a
/// solid revolve's is, when the revolve is made and when its axis is changed in Edit Feature.
#[test]
fn a_surface_revolve_axis_maps_into_a_moved_component() {
    let made = |command: &str, turned: bool| {
        let mut s = moved_part();
        if turned {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Ring", "axis": {"origin": [50, 0, 0], "dir": [0, 0, 1]}, "name": "Turn"});
        if command == "solid.revolve" {
            p["operation"] = json!("new");
        }
        run(&mut s, command, p.clone());
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        let first = world_bbox(&s, &body);
        // Edit Feature with a new axis, also given in the world: 2 mm along the sketch's X, which
        // the quarter turn lays along the world's Y.
        p["axis"]["origin"] = if turned { json!([50, 2, 0]) } else { json!([52, 0, 0]) };
        run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": p}));
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        (first, world_bbox(&s, &body))
    };
    for turned in [false, true] {
        let (solid, solid_edit) = made("solid.revolve", turned);
        let (surface, surface_edit) = made("surface.revolve", turned);
        assert!(near(solid.0, surface.0) && near(solid.1, surface.1), "turned {turned}: {solid:?} against {surface:?}");
        assert!(
            near(solid_edit.0, surface_edit.0) && near(solid_edit.1, surface_edit.1),
            "turned {turned}, edited: {solid_edit:?} against {surface_edit:?}"
        );
    }
}

/// Part placed by `place`, or left where it is, and active, with a 3 by 6 rectangle on the world XZ
/// plane, 2 mm off the world Z axis and 10 mm up.
fn part_with_a_ring_profile(place: Option<&Value>) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "activate": true}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [50, 0, 0], "body_name": "Block"}));
    if let Some(place) = place {
        run(&mut s, "occurrence.move", place.clone());
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Ring"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 10], "p1": [5, 16]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// X, Y or Z given to a revolve is the world's axis in a moved or turned component (#37646), as the
/// same axis given as `{origin, dir}` is, for a new revolve and for one that is redefined.
#[test]
fn a_revolve_about_a_world_axis_by_name_turns_about_it_in_a_placed_component() {
    let places = [
        json!({"occurrence": "Part:1", "translate": [20, 0, 0]}),
        json!({"occurrence": "Part:1", "axis": [0, 1, 0], "angle": "90 deg"}),
        json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}),
        json!({"occurrence": "Part:1", "translate": [7, -3, 11], "axis": [1, 2, 3], "angle": "40 deg"}),
    ];
    let line = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    for command in ["solid.revolve", "surface.revolve"] {
        let params = |axis: &Value| {
            let mut p = json!({"sketch": "Ring", "profiles": [0], "axis": axis, "name": "Turn", "body_name": "Turned"});
            if command == "solid.revolve" {
                p["operation"] = json!("new");
            }
            p
        };
        for place in &places {
            for axis in [json!("Z"), json!({"type": "world", "axis": "Z"}), line.clone()] {
                let mut s = part_with_a_ring_profile(Some(place));
                run(&mut s, command, params(&axis));
                let (lo, hi) = world_bbox(&s, "Turned");
                let whole = |lo: Vec3, hi: Vec3| lo.dist(Vec3::new(-5.0, -5.0, 10.0)) < 0.05 && hi.dist(Vec3::new(5.0, 5.0, 16.0)) < 0.05;
                assert!(whole(lo, hi), "{command} {axis} after {place}: {lo:?} {hi:?}");
                if command == "solid.revolve" {
                    let ring = std::f64::consts::PI * (25.0 - 4.0) * 6.0;
                    let v = run(&mut s, "inspect.measure", json!({"bodies": ["Turned"]}))["total"]["volume_mm3"].as_f64().unwrap();
                    assert!((v - ring).abs() < 1e-3 * ring, "{axis} after {place}: {v} instead of {ring}");
                }
            }
            // One about another line of the sketch's plane, redefined to turn about Z.
            let mut s = part_with_a_ring_profile(Some(place));
            run(&mut s, command, params(&json!({"origin": [-1, 0, 0], "dir": [0, 0, 1]})));
            run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": params(&json!("Z"))}));
            let (lo, hi) = world_bbox(&s, "Turned");
            assert!(lo.dist(Vec3::new(-5.0, -5.0, 10.0)) < 0.05 && hi.dist(Vec3::new(5.0, 5.0, 16.0)) < 0.05, "{command} redefined: {lo:?} {hi:?}");
        }
    }
}

/// A revolve saved about Z before its component moved turns about the component's own Z. It keeps
/// that axis when its saved form is sent back, and takes the world's when Z is given by name.
#[test]
fn a_revolve_saved_about_a_named_axis_keeps_it_when_its_component_moves() {
    for command in ["solid.revolve", "surface.revolve"] {
        let mut s = part_with_a_ring_profile(None);
        let params = |axis: Value| {
            let mut p = json!({"sketch": "Ring", "profiles": [0], "axis": axis, "angle": "360 deg", "name": "Turn", "body_name": "Turned"});
            if command == "solid.revolve" {
                p["operation"] = json!("new");
            }
            p
        };
        run(&mut s, command, params(json!("Z")));
        let saved = |s: &mut Session| run(s, "timeline.inspect", json!({"feature": "Turn"}))["definition"]["axis"].clone();
        let named = json!({"type": "world", "axis": "Z"});
        assert_eq!(saved(&mut s), named, "{command}: a component in place saves the axis by name");
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [20, 0, 0]}));
        let moved = |s: &Session| {
            let (lo, hi) = world_bbox(s, "Turned");
            lo.dist(Vec3::new(15.0, -5.0, 10.0)) < 0.05 && hi.dist(Vec3::new(25.0, 5.0, 16.0)) < 0.05
        };
        assert!(moved(&s), "{command}: the revolve moves with its component");
        // The saved form, and the line it is in the world, as Edit Feature gives it.
        for axis in [named.clone(), json!({"origin": [20, 0, 0], "dir": [0, 0, 1]})] {
            run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": params(axis.clone())}));
            assert_eq!(saved(&mut s), named, "{command}: {axis}");
            assert!(moved(&s), "{command}: {axis} moved the revolve");
        }
        // The saved form is the component's own axis also when another one was saved.
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": "Turn", "command": command, "params": params(json!({"origin": [19, 0, 0], "dir": [0, 0, 1]}))}),
        );
        assert_ne!(saved(&mut s), named, "{command}: the premise, a line");
        run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": params(named.clone())}));
        assert_eq!(saved(&mut s), named, "{command}: over a line");
        assert!(moved(&s), "{command}: over a line");
        // By name: the world's Z, 20 mm from the component's. The profile now stands at x 22 to 25.
        run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": params(json!("Z"))}));
        let (lo, hi) = world_bbox(&s, "Turned");
        assert!(lo.dist(Vec3::new(-25.0, -25.0, 10.0)) < 0.2 && hi.dist(Vec3::new(25.0, 25.0, 16.0)) < 0.2, "{command} by name: {lo:?} {hi:?}");
    }
}

/// A revolve in the root about Z, of a sketch in a part moved since and not captured: Edit Feature
/// gives its axis back by name, and changing only the angle leaves the axis as saved (#37646).
#[test]
fn a_root_revolve_about_a_named_axis_keeps_it_while_its_sketchs_part_is_moved() {
    let mut s = part_with_a_ring_profile(None);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let params = |angle: &str| json!({"sketch": "Ring", "profiles": [0], "axis": "Z", "angle": angle, "operation": "new", "name": "Turn", "body_name": "Turned"});
    run(&mut s, "solid.revolve", params("90 deg"));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [20, 0, 0], "capture": false}));
    assert!(!s.pending_moves.is_empty(), "the move is not captured");
    run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": "solid.revolve", "params": params("180 deg")}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature": "Turn"}))["definition"].clone();
    assert_eq!(definition["axis"], json!({"type": "world", "axis": "Z"}));
}

/// A surface revolve about a picked edge of a moved component turns about that edge where it is
/// shown, as one about the same axis given as `{origin, dir}` does.
#[test]
fn a_surface_revolve_about_a_picked_edge_of_a_moved_component() {
    let made = |axis: Value| {
        let mut s = moved_part();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.revolve", json!({"sketch": "Ring", "axis": axis, "name": "Turn"}));
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        world_bbox(&s, &body)
    };
    // The block's vertical edge at its corner, shown at world x = 50.
    let edge = made(json!({"edge": [50, 0, 5]}));
    let line = made(json!({"origin": [50, 0, 0], "dir": [0, 0, 1]}));
    assert!(near(edge.0, line.0) && near(edge.1, line.1), "{edge:?} against {line:?}");
}

/// A revolve axis written `{x, y, z}` maps into a moved or turned component like `[x, y, z]`:
/// an origin of numbers or expressions, and a direction.
#[test]
fn an_object_form_axis_maps_into_a_moved_component() {
    let made = |turned: bool, origin: Value, dir: Value| {
        let mut s = moved_part();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "50 mm"}));
        if turned {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let axis = json!({"origin": origin, "dir": dir});
        run(&mut s, "solid.revolve", json!({"sketch": "Ring", "axis": axis, "operation": "new", "body_name": "Ring"}));
        world_bbox(&s, "Ring")
    };
    for turned in [false, true] {
        // Origins, about the component's own Z axis (world x = 50, which a turn about Z keeps).
        let array = made(turned, json!([50, 0, 0]), json!([0, 0, 1]));
        for origin in [json!({"x": 50, "y": 0, "z": 0}), json!({"x": "W", "y": 0, "z": "0 mm"})] {
            let object = made(turned, origin.clone(), json!([0, 0, 1]));
            assert!(near(array.0, object.0) && near(array.1, object.1), "turned {turned}, {origin}: {array:?} against {object:?}");
        }
        // A direction, along the sketch's own X axis 8 mm below it: the world's X, or its Y once
        // turned.
        let (dir, dir_xyz) =
            if turned { (json!([0, 1, 0]), json!({"x": 0, "y": 1, "z": 0})) } else { (json!([1, 0, 0]), json!({"x": 1, "y": 0, "z": 0})) };
        let array = made(turned, json!([50, 0, -8]), dir);
        let object = made(turned, json!([50, 0, -8]), dir_xyz);
        assert!(near(array.0, object.0) && near(array.1, object.1), "turned {turned}, direction: {array:?} against {object:?}");
    }
}

#[test]
fn a_coil_axis_vector_in_either_form_turns_into_the_component_frame() {
    let mut s = moved_part();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
    // The component's local X axis points along world Y after the quarter turn.
    for axis in [json!([0, 2, 0]), json!({"x": 0, "y": 2, "z": 0})] {
        let params = json!({"axis": axis});
        let mapped = crate::frames::to_local(&s, "solid.coil", &params).unwrap().unwrap_or_else(|| panic!("did not map {params}"));
        assert!(near(crate::params::vec3(&mapped["axis"]).unwrap(), Vec3::new(2.0, 0.0, 0.0)), "{params} mapped to {mapped}");
    }
}

/// A hole whose position and direction are written `{x, y, z}` is drilled like one written
/// `[x, y, z]`, in a turned component picked from the root: the direction turns with the body.
#[test]
fn an_object_form_hole_turns_with_the_picked_body() {
    let drilled = |position: Value, direction: Value| {
        let mut s = moved_part();
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg", "origin": [50, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let before = volume(&mut s);
        run(&mut s, "solid.hole", json!({"position": position, "direction": direction, "diameter": 4, "depth": 5, "name": "Drill"}));
        // Where and which way it was drilled, as saved in the component's frame.
        let saved = run(&mut s, "timeline.inspect", json!({"feature": "Drill"}))["definition"].clone();
        (before - volume(&mut s), saved)
    };
    // The block's face at the top of the world once turned, at its middle.
    let mut s = moved_part();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg", "origin": [50, 0, 0]}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
    let (lo, hi) = world_bbox(&s, &body);
    let (x, y, z) = ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z);
    let (array, array_saved) = drilled(json!([x, y, z]), json!([0, 0, -1]));
    let (object, object_saved) = drilled(json!({"x": x, "y": y, "z": z}), json!({"x": 0, "y": 0, "z": -1}));
    // A flat-bottomed hole of radius 2, 5 deep.
    let bore = std::f64::consts::PI * 4.0 * 5.0;
    assert!((array - bore).abs() < 1e-6 * bore, "array form cut {array}");
    assert!((object - bore).abs() < 1e-6 * bore, "object form cut {object}");
    assert_eq!(array_saved, object_saved);
}

/// An edge picked with a point written `{x, y, z}` in a list is found in a moved component, as
/// one written `[x, y, z]` is.
#[test]
fn an_object_form_pick_in_a_list_maps_into_a_moved_component() {
    let filleted = |edge: Value| {
        let mut s = moved_part();
        let before = volume(&mut s);
        // The edge along X at the top front: world (65, 0, 10).
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 2}));
        before - volume(&mut s)
    };
    let array = filleted(json!([65, 0, 10]));
    let object = filleted(json!({"x": 65, "y": 0, "z": 10}));
    assert!((array - object).abs() < 1e-9 * array.max(1.0), "{array} against {object}");
}

/// Scale of a part moved and turned, with the part or the root active: the body grows about the
/// point given in the world, the block's corner (30, 20, 0) where the part shows it, which stays.
#[test]
fn scale_of_a_moved_and_turned_part_is_about_the_world_point() {
    for root in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5]}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5]}));
        let corner = solidcraft_doc::apply_point(&s.active_component_frame(), Vec3::new(30.0, 20.0, 0.0));
        if root {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "origin": [corner.x, corner.y, corner.z]}));
        let b = s.model.state().body("Block").unwrap().mesh().bounds();
        let (lo, hi) = (Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 20.0));
        assert!(b.min.dist(lo) < 1e-6 && b.max.dist(hi) < 1e-6, "root active {root}: {:?} {:?}", b.min, b.max);
    }
}

/// A fillet's other points, given in the world, are found in a moved component as its edges are:
/// the faces of a fillet by faces, a corner setback's vertex, and a variable fillet's start.
#[test]
fn fillet_faces_setbacks_and_start_map_into_a_moved_component() {
    // What a fillet removes from the part where it was made (local points), and from the part
    // moved 50 mm along X (the same points in the world).
    let removed = |local: Value, world: Value| {
        let mut home = moved_part();
        run(&mut home, "occurrence.move", json!({"occurrence": "Part:1", "translate": [-50, 0, 0]}));
        let v0 = volume(&mut home);
        run(&mut home, "solid.fillet", local);
        let mut moved = moved_part();
        run(&mut moved, "solid.fillet", world);
        (v0 - volume(&mut home), v0 - volume(&mut moved))
    };
    // The block's top face, rounded all round.
    let (home, moved) = removed(json!({"faces": [[15, 10, 10]], "radius": 1}), json!({"faces": [[65, 10, 10]], "radius": 1}));
    assert!(home > 1.0 && (home - moved).abs() < 1e-6 * home, "faces: {home} against {moved}");
    // Three edges meeting at the corner (30, 0, 10), set back 4 mm there.
    let corner =
        |x: f64| json!({"edges": [[x - 15.0, 0, 10], [x, 10, 10], [x, 0, 5]], "radius": 2, "setbacks": [{"vertex": [x, 0, 10], "distance": 4}]});
    let (home, moved) = removed(corner(30.0), corner(80.0));
    assert!(home > 1.0 && (home - moved).abs() < 1e-6 * home, "setbacks: {home} against {moved}");
    // Radius 1 at the start (local x = 0), 3 at the far end: a point 0.5 mm in from both faces
    // stays in the material at the start and is cut away at the far end. Moved, and also turned a
    // quarter about Z there (local x along world Y).
    for (turn, edge, start) in [(false, [65, 0, 10], [50, 0, 10]), (true, [50, 15, 10], [50, 0, 10])] {
        let mut s = moved_part();
        if turn {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
        }
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 1, "radius2": 3, "type": "variable", "start": start}));
        let state = s.model.state();
        let body = &state.body("Body1").unwrap().body;
        let at = |x: f64| body.classify_point(Vec3::new(x, 0.5, 9.5)).unwrap();
        assert_eq!((at(0.5), at(29.5)), (solidcraft_kernel::PointClass::Inside, solidcraft_kernel::PointClass::Outside), "turned: {turn}");
    }
}

/// A revolve axis given only by its direction passes through the world origin in a moved
/// component, as one with `origin: [0, 0, 0]` does: solid and surface revolves, made and edited.
#[test]
fn an_axis_without_an_origin_passes_through_the_world_origin() {
    let made = |command: &str, axis: Value| {
        let mut s = moved_part();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Ring", "axis": axis, "name": "Turn"});
        if command == "solid.revolve" {
            p["operation"] = json!("new");
        }
        run(&mut s, command, p.clone());
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        let first = world_bbox(&s, &body);
        // Edit Feature with the same axis given again.
        run(&mut s, "timeline.redefine", json!({"feature": "Turn", "command": command, "params": p}));
        let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        (first, world_bbox(&s, &body))
    };
    for command in ["solid.revolve", "surface.revolve"] {
        let (given, given_edit) = made(command, json!({"origin": [0, 0, 0], "dir": [0, 0, 1]}));
        let (omitted, omitted_edit) = made(command, json!({"dir": [0, 0, 1]}));
        assert!(near(given.0, omitted.0) && near(given.1, omitted.1), "{command}: {given:?} against {omitted:?}");
        assert!(
            near(given_edit.0, omitted_edit.0) && near(given_edit.1, omitted_edit.1),
            "{command}, edited: {given_edit:?} against {omitted_edit:?}"
        );
    }
}

/// A new placement given to `timeline.redefine` is still a world point.
#[test]
fn a_new_primitive_placement_is_still_mapped_from_the_world() {
    let mut s = moved_part();
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "solid.cylinder", json!({"base": [60, 10, 10], "radius": 2, "height": 5, "operation": "new", "name": "Peg"}));
    let base = |s: &mut Session| run(s, "timeline.inspect", json!({"feature": "Peg"}))["definition"]["base"].clone();
    assert_eq!(base(&mut s), json!([10.0, 10.0, 10.0]));
    let redefine = |s: &mut Session, at: Value| {
        run(
            s,
            "timeline.redefine",
            json!({"feature": "Peg", "command": "solid.cylinder", "params": {"base": at, "radius": 3, "height": 5, "operation": "new"}}),
        );
    };
    redefine(&mut s, json!([10, 10, 10]));
    assert_eq!(base(&mut s), json!([10.0, 10.0, 10.0]));
    redefine(&mut s, json!([70, 10, 10]));
    assert_eq!(base(&mut s), json!([20.0, 10.0, 10.0]));
}

/// #29622: a pick on a moved part is taken into the part's frame also where the history marker is before
/// the part's body: the edit is the same wherever the marker is. It was saved as a world point, so a
/// Hole or a Shell went to another place without a message.
#[test]
fn an_edit_with_the_marker_before_the_body_keeps_its_picks_on_a_moved_part() {
    let top = [20, 30, 10];
    let edits = [
        ("solid.hole", json!({"position": top, "diameter": 5}), json!({"position": top, "diameter": 6})),
        ("solid.shell", json!({"faces": [top], "thickness": 1}), json!({"faces": [top], "thickness": 2})),
        ("solid.fillet", json!({"edges": [[10, 20, 5]], "radius": 1}), json!({"edges": [[10, 20, 5]], "radius": 2})),
        ("solid.transform_face", json!({"face": top, "translate": [0, 0, 1]}), json!({"face": top, "translate": [0, 0, 2]})),
    ];
    for (command, made, edited) in edits {
        let edit_at = |marker: Option<usize>| {
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [10, 20, 0], "capture": true}));
            let id = run(&mut s, command, made.clone())["feature"].as_u64().unwrap();
            if let Some(marker) = marker {
                run(&mut s, "timeline.roll_to", json!({"position": marker}));
                assert_eq!(s.model.state().bodies.len(), marker, "{command}");
            }
            run(&mut s, "timeline.redefine", json!({"feature": id, "command": command, "params": edited}));
            assert_eq!(s.doc.marker, marker, "{command}");
            let end = s.doc.features.len();
            run(&mut s, "timeline.roll_to", json!({"position": end}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command}, marker {marker:?}: {:?}", s.model.results);
            let definition = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"].clone();
            (definition, world_bbox(&s, "Block"), volume(&mut s))
        };
        let expected = edit_at(None);
        for marker in [0, 1] {
            let got = edit_at(Some(marker));
            assert_eq!(got.0, expected.0, "{command}, marker {marker}");
            assert!(near(got.1.0, expected.1.0) && near(got.1.1, expected.1.1), "{command}, marker {marker}: {got:?}");
            assert!((got.2 - expected.2).abs() < 1e-6, "{command}, marker {marker}: {} instead of {}", got.2, expected.2);
        }
    }
}

/// #29622: a construction plane, axis or point of the design or of another part, picked on a moved part,
/// keeps the name of what was picked wherever the history marker is. Behind the marker the name was
/// lost, and a normal's face took the name of another one.
#[test]
fn an_edited_construction_feature_keeps_its_pick_names_with_the_marker_before_the_body() {
    let edits = [
        (
            "construct.axis.normal_to_face",
            json!({"face": {"face": [20, 25, 10]}, "point": {"point": [20, 25, 10]}}),
            json!({"face": {"face": [10, 30, 5]}, "point": {"point": [10, 30, 5]}}),
        ),
        ("construct.point.vertex", json!({"point": {"vertex": [10, 20, 10]}}), json!({"point": {"vertex": [50, 50, 10]}})),
        (
            "construct.plane.two_edges",
            json!({"a": {"edge": [30, 20, 0]}, "b": {"edge": [30, 50, 10]}}),
            json!({"a": {"edge": [30, 20, 10]}, "b": {"edge": [30, 50, 0]}}),
        ),
    ];
    for (command, made, edited) in edits {
        for owner in ["root", "Other", "Part"] {
            let edit_at = |marker: Option<usize>| {
                let mut s = Session::default();
                let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
                run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
                run(&mut s, "component.activate", json!({"component": 0}));
                run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [10, 20, 0], "capture": true}));
                let other = run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
                run(&mut s, "component.activate", json!({"component": 0}));
                run(
                    &mut s,
                    "occurrence.move",
                    json!({"occurrence": other["occurrence"], "translate": [3, 5, 7], "axis": [0, 0, 1], "angle": "90 deg", "capture": true}),
                );
                if owner != "root" {
                    run(&mut s, "component.activate", json!({"component": owner}));
                }
                let id = run(&mut s, command, made.clone())["feature"].as_u64().unwrap();
                run(&mut s, "component.activate", json!({"component": 0}));
                if let Some(marker) = marker {
                    run(&mut s, "timeline.roll_to", json!({"position": marker}));
                }
                run(&mut s, "timeline.redefine", json!({"feature": id, "command": command, "params": edited}));
                assert_eq!(s.doc.marker, marker, "{command} of {owner}");
                let end = s.doc.features.len();
                run(&mut s, "timeline.roll_to", json!({"position": end}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command} of {owner}: {:?}", s.model.results);
                run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"].clone()
            };
            let expected = edit_at(None);
            assert!(expected.to_string().contains("F3:"), "the picks are named: {expected}");
            for marker in [0, 1] {
                assert_eq!(edit_at(Some(marker)), expected, "{command} of {owner}, marker {marker}");
            }
        }
    }
}

/// The user's "big square": a sketch made in the root on a moved component's face lies on the
/// face where it is shown, its projected loop on the face's edges (moved and turned), and it
/// follows when the occurrence moves on.
#[test]
fn root_sketch_on_a_moved_components_face() {
    let mut s = block_in_component();
    run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "translate": [100, 0, 0]}));
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [120, 15, 20]}, "name": "Top"}));
    assert!(!r["projected"].is_null(), "the face's edges are projected: {r}");
    run(&mut s, "sketch.finish", json!({}));
    let pts = sketch_world_points(&mut s, "Top");
    assert!(pts.len() >= 4, "{pts:?}");
    // Every point but the sketch's origin (the model origin on the face plane).
    for p in pts.iter().filter(|p| !near(**p, Vec3::new(0.0, 0.0, 20.0))) {
        assert!((p.z - 20.0).abs() < 1e-6 && p.x > 100.0 - 1e-6 && p.x < 140.0 + 1e-6 && p.y > -1e-6 && p.y < 30.0 + 1e-6, "{p:?}");
    }
    for corner in [Vec3::new(100.0, 0.0, 20.0), Vec3::new(140.0, 30.0, 20.0)] {
        assert!(pts.iter().any(|p| near(*p, corner)), "{corner:?} in {pts:?}");
    }
    assert_eq!(s.doc.find_feature("Top").unwrap().component, 0, "the sketch is the root's");

    // Turned 90 degrees about Z (around the world origin): the top face is now x -30..0, y 0..40.
    let mut s = block_in_component();
    run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [-15, 20, 20]}, "name": "Top"}));
    run(&mut s, "sketch.finish", json!({}));
    let pts = sketch_world_points(&mut s, "Top");
    for corner in [Vec3::new(0.0, 0.0, 20.0), Vec3::new(-30.0, 40.0, 20.0)] {
        assert!(pts.iter().any(|p| near(*p, corner)), "{corner:?} in {pts:?}");
    }
    // Projected geometry stays on the face when the occurrence moves on (the link re-resolves).
    run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "translate": [0, 0, 5]}));
    let pts = sketch_world_points(&mut s, "Top");
    assert!(pts.iter().any(|p| near(*p, Vec3::new(-30.0, 40.0, 25.0))), "{pts:?}");
}

/// (#558) With the root active, construction geometry, a hole and Press Pull picked on a moved
/// component land on it where it is shown, and so do picks on a pasted instance.
#[test]
fn root_picks_on_a_moved_component_build_where_it_is_shown() {
    let mut s = moved_part();
    run(&mut s, "component.activate", json!({"component": "root"}));
    // The block spans world x 50…80, y 0…20, z 0…10.
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [65, 0, 0]}, "name": "FrontEdge"}));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [50, 0, 10]}, "b": {"vertex": [80, 0, 10]}, "c": {"vertex": [50, 20, 10]}, "name": "Lid"}),
    );
    let lid = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Lid").unwrap().2;
    assert!((lid.origin.z - 10.0).abs() < 1e-6 && lid.normal().z.abs() > 1.0 - 1e-9, "{lid:?}");
    let st = s.model.state();
    let axis = st.construct.iter().find(|c| c.name == "FrontEdge").map(|c| c.geom.clone()).unwrap();
    let solidcraft_doc::construct::ConstructGeom::Axis { origin, dir } = axis else { panic!("{axis:?}") };
    assert!(origin.y.abs() < 1e-6 && origin.z.abs() < 1e-6 && dir.x.abs() > 1.0 - 1e-9, "{origin:?} {dir:?}");
    let v0 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [60, 10, 10], "diameter": 4, "depth": 5}));
    let v1 = volume(&mut s);
    assert!(v1 < v0 - 1.0, "the hole cut the moved block: {v0} {v1}");
    run(&mut s, "solid.press_pull", json!({"face": [80, 10, 5], "distance": 2}));
    assert!(volume(&mut s) > v1 + 1.0, "press pull grew the moved block");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    // A pasted instance 40 mm further along y.
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 40, 0]}));
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [65, 40, 0]}, "t": 0.5, "name": "Across"}));
    let across = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Across").unwrap().2;
    assert!((across.origin.y - 40.0).abs() < 1e-6, "{across:?}");
}

/// #17623: a root hole at a point of a sketch on one part's face, cutting every body, drills
/// that part only: another part, turned and moved away, is met where it is shown, not at the
/// same point in its own frame. Redefined with `targets`, the hole drills just those bodies.
#[test]
fn a_root_hole_at_sketch_points_drills_only_the_part_it_reaches() {
    let mut s = two_parts(0.0, [0.0; 3]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "axis": [0, 0, 1], "angle": "180 deg", "translate": [-10, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Pts", "project_edges": false}));
    run(&mut s, "sketch.point", json!({"point": [20, 15], "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    let hole = json!({"sketch": "Pts", "points": ["c"], "single": true, "diameter": 5, "depth": 4});
    let mut every = hole.clone();
    every["participants"] = json!(["*"]);
    every["name"] = json!("H");
    run(&mut s, "solid.hole", every);
    assert!(body_volume(&s, "Base block") < BLOCK - 1.0, "the hole drills Base: {}", body_volume(&s, "Base block"));
    assert!((body_volume(&s, "Cap block") - BLOCK).abs() < 1e-6, "Cap is not drilled: {}", body_volume(&s, "Cap block"));

    let mut only = hole;
    only["targets"] = json!(["Base block"]);
    run(&mut s, "timeline.redefine", json!({"feature": "H", "command": "solid.hole", "params": only}));
    assert_eq!(s.doc.find_feature("H").unwrap().participants, vec!["Base block".to_string()]);
    assert!(body_volume(&s, "Base block") < BLOCK - 1.0 && (body_volume(&s, "Cap block") - BLOCK).abs() < 1e-6);
}

/// #17655: a root rib sketched across one part, with every body taking part, joins that part
/// only: another part, turned and moved away, is met where it is shown, not at the same place in
/// its own frame. Redefined with one body taking part, it is the same.
#[test]
fn a_root_rib_joins_only_the_part_its_sketch_is_across() {
    let mut s = two_parts(0.0, [0.0; 3]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "axis": [0, 0, 1], "angle": "180 deg", "translate": [-10, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 15], [30, 15]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "participants": ["*"], "name": "R"}));
    // The wall is 20 long, 4 thick and 5 tall, from the line down to the top of Base.
    assert!((body_volume(&s, "Base block") - 12400.0).abs() < 1e-6, "{}", body_volume(&s, "Base block"));
    assert!((body_volume(&s, "Cap block") - BLOCK).abs() < 1e-6, "{}", body_volume(&s, "Cap block"));

    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "R", "command": "solid.rib", "params": {"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "participants": ["Base block"]}}),
    );
    assert_eq!(s.doc.find_feature("R").unwrap().participants, vec!["Base block".to_string()]);
    assert!((body_volume(&s, "Base block") - 12400.0).abs() < 1e-6 && (body_volume(&s, "Cap block") - BLOCK).abs() < 1e-6);
}

/// #17655: an open-ended rib stops at the face of a moved body that does not take part, where that
/// body is shown: Cap, shown beside Base and 2 mm up, is the floor under the part of the wall
/// that runs past Base's end, not Cap's unmoved place.
#[test]
fn a_root_rib_stops_at_a_moved_part_that_does_not_take_part() {
    let mut s = two_parts(0.0, [0.0; 3]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "translate": [40, 0, 2]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 17], [60, 17]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "participants": ["Base block"]}));
    // The wall is 4 thick and runs from the line at 17 down to a face, 2 mm into the body there (the
    // overlap, as the samples are 1 mm apart): above Base's top (10) it is 7 tall over x 30..40
    // (area 70), and above Cap's shown top (12) it reaches down to 10, 7 tall over x 40..60 (area
    // 140), where Cap found unmoved would leave it 12 tall. The sample on the seam at x = 40
    // meets Cap's top with the shared face 2 mm below it, so its overlap is 1, not 2: the wall's
    // underside runs (39, 8), (40, 11), (41, 10), which leaves out 1/6 + 1/2 of area above 10.
    // Volume 12000 + 4 * (70 + 140 - 2/3) = 12000 + 2512/3.
    assert!((body_volume(&s, "Base block") - (12000.0 + 2512.0 / 3.0)).abs() < 1e-6, "{}", body_volume(&s, "Base block"));
    assert!((body_volume(&s, "Cap block") - BLOCK).abs() < 1e-6, "{}", body_volume(&s, "Cap block"));
}

/// #6000: in a turned component, a named plane ("XY") is the component's own; an explicit
/// `{origin, x_dir, y_dir}` is world unless `frame: "component"` says otherwise. The reply says
/// which, with a note when the two differ.
#[test]
fn an_explicit_sketch_plane_is_read_in_the_frame_asked_for() {
    let mut s = moved_part();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "30 deg", "move_grounded": true}));
    let explicit = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let centre = |s: &mut Session, name: &str, p: Value| {
        let r = run(s, "sketch.create", p);
        run(s, "sketch.circle.center", json!({"center": [20, 10], "radius": 6}));
        run(s, "sketch.finish", json!({}));
        (r, *sketch_world_points(s, name).last().unwrap())
    };
    let (named, own) = centre(&mut s, "Named", json!({"plane": "XY", "name": "Named"}));
    assert!(named.get("frame").is_none(), "{named}");
    assert!((own.z - 5.0).abs() < 1e-6, "the component's XY is turned with it: {own:?}");

    let (world, at) = centre(&mut s, "World", json!({"plane": explicit, "name": "World"}));
    assert_eq!(world["frame"], "world");
    assert!(world["note"].as_str().is_some_and(|n| n.contains("frame")), "{world}");
    assert!(at.z.abs() < 1e-6, "today's reading: on the world XY plane: {at:?}");

    let (comp, at) = centre(&mut s, "Own", json!({"plane": explicit, "frame": "component", "name": "Own"}));
    assert_eq!(comp["frame"], "component");
    assert!(comp.get("note").is_none(), "{comp}");
    assert!(near(at, own), "the component's XY written out: {at:?} vs {own:?}");

    // Redefine reads the same way.
    let r = run(&mut s, "sketch.redefine", json!({"sketch": "World", "plane": explicit, "frame": "component"}));
    assert_eq!(r["frame"], "component");
    assert!(near(*sketch_world_points(&mut s, "World").last().unwrap(), own));

    for (p, why) in [(json!({"plane": "XY", "frame": "component"}), "explicit"), (json!({"plane": explicit, "frame": "local"}), "world")] {
        let e = s.execute("sketch.create", &p).expect_err("refused").to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
}

/// #3383: a root body joined into a body of a component turned a quarter turn about X stays where
/// it is in the world: the join overlaps the plate by 10 x 5 x 5 and is one solid. When the
/// component moves on, the join follows where both bodies are placed.
#[test]
fn a_combine_tool_stays_where_it_is_placed() {
    let mut s = Session::default();
    // The design's first part is grounded when it is made (#2804); this one is moved.
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -25], "operation": "new", "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Boss"]}));
    let lumps = |s: &Session| s.model.state().body("Plate").map(|b| b.body.lumps().unwrap().len());
    assert_eq!(lumps(&s), Some(1), "the boss overlaps the plate where it is shown");
    assert!((volume(&mut s) - 16750.0).abs() < 1e-6, "{}", volume(&mut s));
    let (lo, hi) = world_bbox(&s, "Plate");
    assert!(near(lo, Vec3::new(-20.0, -10.0, -25.0)) && near(hi, Vec3::new(20.0, 5.0, 20.0)), "{lo:?} {hi:?}");
    // Raised 10 mm, the plate (z -10..30) clears the boss (z -25..-15).
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10]}));
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!(lumps(&s), Some(2), "the boss stays where it is in the world");
    assert!((volume(&mut s) - 17000.0).abs() < 1e-6, "{}", volume(&mut s));
}

/// #22426: with a component turned a quarter turn about X active (as a STEP part stood up), a
/// box's corner and sizes and a cylinder's base and `[x, y, z]` axis are all read along the world
/// axes. Edit Feature gives back what the box saved, in the component's frame, and keeps it. An
/// axis named X, Y or Z is read the same way (#21098).
#[test]
fn primitives_in_a_turned_active_component_take_world_axes() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    let (lo, hi) = world_bbox(&s, "Plate");
    assert!(near(lo, Vec3::new(0.0, -5.0, 0.0)) && near(hi, Vec3::new(20.0, 0.0, 10.0)), "{lo:?} {hi:?}");
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let boxes = [
        (json!({"corner": [0, 0, 10], "length": 4, "width": 2, "height": 1}), Vec3::new(0.0, 0.0, 10.0), Vec3::new(4.0, 2.0, 11.0)),
        (
            json!({"corner": ["2 mm", 0, "5 mm + 5 mm"], "length": "4 mm", "width": 2, "height": "1 mm"}),
            Vec3::new(2.0, 0.0, 10.0),
            Vec3::new(6.0, 2.0, 11.0),
        ),
        (json!({"center": [2, 1, 10.5], "length": 4, "width": 2, "height": 1}), Vec3::new(0.0, 0.0, 10.0), Vec3::new(4.0, 2.0, 11.0)),
    ];
    for (k, (params, want_lo, want_hi)) in boxes.into_iter().enumerate() {
        let name = format!("Key{k}");
        let mut p = params.clone();
        p["operation"] = json!("new");
        p["name"] = json!(name);
        p["body_name"] = json!(name);
        run(&mut s, "solid.box", p);
        let (lo, hi) = world_bbox(&s, &name);
        assert!(near(lo, want_lo) && near(hi, want_hi), "box {params}: {lo:?} {hi:?}");
        let d = run(&mut s, "timeline.inspect", json!({"feature": name}))["definition"].clone();
        let placement = if d["centred"] == json!(true) { "center" } else { "corner" };
        let edited = json!({placement: d["corner"], "length": d["length"], "width": d["width"], "height": d["height"], "operation": "new"});
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": "solid.box", "params": edited}));
        let (lo, hi) = world_bbox(&s, &name);
        assert!(near(lo, want_lo) && near(hi, want_hi), "box {params} after Edit Feature: {lo:?} {hi:?}");
    }
    // Sizes that define parameters: the corner keeps following them.
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 10], "length": "kl = 4", "width": "kw = 2", "height": "kh = 1", "operation": "new", "name": "Defined", "body_name": "Defined"}),
    );
    let (lo, hi) = world_bbox(&s, "Defined");
    assert!(near(lo, Vec3::new(0.0, 0.0, 10.0)) && near(hi, Vec3::new(4.0, 2.0, 11.0)), "defined sizes: {lo:?} {hi:?}");
    for (name, value) in [("kl", "8 mm"), ("kw", "6 mm"), ("kh", "3 mm")] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
    }
    let (lo, hi) = world_bbox(&s, "Defined");
    assert!(near(lo, Vec3::new(0.0, 0.0, 10.0)) && near(hi, Vec3::new(8.0, 6.0, 13.0)), "changed parameters: {lo:?} {hi:?}");
    for (k, axis) in [json!([0, 0, 1]), json!(["0", "0", "1"])].into_iter().enumerate() {
        let name = format!("Pin{k}");
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 1, "height": 3, "base": [10, 0, 10], "axis": axis, "operation": "new", "name": name, "body_name": name}),
        );
        let (lo, hi) = world_bbox(&s, &name);
        assert!(lo.dist(Vec3::new(9.0, -1.0, 10.0)) < 1e-3 && hi.dist(Vec3::new(11.0, 1.0, 13.0)) < 1e-3, "cylinder along {axis}: {lo:?} {hi:?}");
    }
}

/// A box's corner and sizes typed after a formula's `=` (#4681), with a turned component active,
/// are read as without it: the corner is mapped into the component's frame, and the size along an
/// axis that points the other way is taken from it. Both put the text inside a larger expression,
/// where the `=` was refused.
#[test]
fn a_box_in_a_turned_active_component_takes_a_leading_equals_sign() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "2 mm"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let p = json!({"corner": ["=w", "=0", "=5 * w"], "length": "=4", "width": "=w", "height": "=w / 2", "operation": "new", "body_name": "Key"});
    run(&mut s, "solid.box", p);
    let (lo, hi) = world_bbox(&s, "Key");
    assert!(near(lo, Vec3::new(2.0, 0.0, 10.0)) && near(hi, Vec3::new(6.0, 2.0, 11.0)), "{lo:?} {hi:?}");
}

/// The volume of one body in its own frame (a component's body once, however often it is placed).
fn body_volume(s: &Session, body: &str) -> f64 {
    s.model.state().body(body).unwrap_or_else(|| panic!("no body {body}")).measure().unwrap().volume
}

/// The body the last feature, a fillet or chamfer, keeps.
fn blend_body(s: &Session) -> Option<String> {
    match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Fillet { body, .. } | solidcraft_doc::FeatureKind::Chamfer { body, .. } => body.as_ref().map(|b| b.0.clone()),
        k => panic!("{k:?}"),
    }
}

/// The points the last feature, a fillet or chamfer, keeps.
fn blend_edges(s: &Session) -> Vec<Vec3> {
    match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Fillet { edges, .. } | solidcraft_doc::FeatureKind::Chamfer { edges, .. } => edges.iter().map(|p| p.0).collect(),
        k => panic!("{k:?}"),
    }
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    let features = s.doc.features.len();
    let err = s.execute(id, &p).expect_err(&format!("{id} {p}")).to_string();
    assert_eq!(s.doc.features.len(), features, "{id} {p}: {err}");
    err
}

#[test]
fn between_faces_requires_the_same_placement_before_mapping_to_the_definition() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component":"Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":copy,"space":"world","translate":[0,100,0]}));
    let err = refused(&mut s, "solid.fillet", json!({"between_faces":[[20,15,10],[20,100,5]],"radius":2}));
    assert!(err.contains("same placement"), "{err}");
    run(&mut s, "solid.fillet", json!({"between_faces":[[20,115,10],[20,100,5]],"radius":2}));
    assert_eq!(blend_edges(&s), vec![Vec3::new(20., 0., 10.)]);
}

/// A 1 mm chamfer of a 40 mm edge between square faces.
const CUT: f64 = 20.0;
/// A box 40 x 30 x 10.
const BLOCK: f64 = 12000.0;

/// Component Base holds "Base block" and component Cap "Cap block", each a 40 x 30 x 10 box,
/// Cap's at `cap_z` in its own frame and its placement moved by `moved`; Base is active.
fn two_parts(cap_z: f64, moved: [f64; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base block"}));
    run(&mut s, "component.create", json!({"name": "Cap", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, cap_z], "body_name": "Cap block"}));
    if moved != [0.0; 3] {
        run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "translate": moved}));
    }
    run(&mut s, "component.activate", json!({"component": "Base"}));
    s
}

/// Component Lower holds "Lower block" (40 x 30 x 10) and component Upper "Upper block" (40 x 30
/// x 2), both from their frames' origins, so Upper's bottom edges lie on Lower's in their own
/// frames. Upper:1 sits on Lower, and a second placement, Upper:2, under it. The root is active.
fn lower_and_uppers() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Lower"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Lower block"}));
    run(&mut s, "component.create", json!({"name": "Upper", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Upper block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Upper:1", "translate": [0, 0, 10]}));
    let under = run(&mut s, "occurrence.copy", json!({"component": "Upper"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": under, "space": "world", "translate": [0, 0, -12]}));
    let (lo, hi) = world_bbox(&s, "Upper block (Upper:2)");
    assert!(near(lo, Vec3::new(0.0, 0.0, -2.0)) && near(hi, Vec3::new(40.0, 30.0, 0.0)), "{lo:?} {hi:?}");
    (s, under)
}

/// A world pick on an edge of a moved part finds that part, though another part has an edge at
/// the same point in its own frame, and the blend keeps the body it found.
#[test]
fn edge_picks_on_a_moved_part_find_it_past_other_parts_frames() {
    let round = (1.0 - std::f64::consts::PI / 4.0) * 40.0;
    for (case, mut s, id, p, body, base, cap) in [
        ("v0", two_parts(0.0, [0.0, 0.0, 50.0]), "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}), "Base block", BLOCK - CUT, BLOCK),
        ("v4", two_parts(0.0, [0.0, 0.0, 50.0]), "solid.chamfer", json!({"edges": [[20, 0, 50]], "distance": 1}), "Cap block", BLOCK, BLOCK - CUT),
        ("v5", two_parts(0.0, [500.0, 0.0, 0.0]), "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}), "Base block", BLOCK - CUT, BLOCK),
        (
            "v6",
            two_parts(0.0, [0.0, 0.0, 50.0]),
            "solid.chamfer",
            json!({"edges": [[20, 0, 0]], "distance": 1, "tangent_chain": false}),
            "Base block",
            BLOCK - CUT,
            BLOCK,
        ),
        ("fillet", two_parts(0.0, [0.0, 0.0, 50.0]), "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 1}), "Base block", BLOCK - round, BLOCK),
        (
            "press_pull",
            two_parts(0.0, [0.0, 0.0, 50.0]),
            "solid.press_pull",
            json!({"edges": [[20, 0, 0]], "distance": 1}),
            "Base block",
            BLOCK - round,
            BLOCK,
        ),
        ("v1 unplaced", two_parts(50.0, [0.0; 3]), "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}), "Base block", BLOCK - CUT, BLOCK),
    ] {
        if case == "v5" {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let features = s.doc.features.len();
        run(&mut s, id, p.clone());
        assert_eq!(s.doc.features.len(), features + 1, "{case}");
        assert_eq!(blend_body(&s).as_deref(), Some(body), "{case}");
        let (b, c) = (body_volume(&s, "Base block"), body_volume(&s, "Cap block"));
        assert!((b - base).abs() < 1e-3 * CUT && (c - cap).abs() < 1e-3 * CUT, "{case}: Base {b}, Cap {c}");
    }
    // The pick on Cap is kept in Cap's frame.
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 50]], "distance": 1}));
    assert_eq!(blend_edges(&s), vec![Vec3::new(20.0, 0.0, 0.0)]);
}

/// #18057: a hole picked on one of two parts drills that part, the way into its face, though the
/// other part has a face at the same point in its own frame (two leaves of a hinge, one turned by
/// its joint). Base holds a 40 x 30 x 10 block from its origin, Cap one from `cap`. The part
/// named is turned 180° about Z and moved 10 mm along -X, so a point (x, y, z) of its own frame
/// is shown at (-x - 10, -y, z). The hole goes in the middle of a face of Cap's block. Cases:
/// Cap's top face (Base's top face is there in Base's frame), with the root or Base active;
/// Cap's bottom face (Base's top face there points the other way); Cap unmoved with Base turned
/// (Base comes first in the model).
#[test]
fn a_hole_picked_on_a_turned_part_drills_it_past_other_parts_frames() {
    // A flat-bottomed hole of diameter 4, 5 deep.
    let bore = std::f64::consts::PI * 2.0 * 2.0 * 5.0;
    let down = Vec3::new(0.0, 0.0, -1.0);
    let mut wrong = Vec::new();
    for (case, cap, turned, active, at, into) in [
        ("top, root active", [0.0, 0.0, 0.0], "Cap:1", "root", [-30.0, -15.0, 10.0], down),
        ("top, Base active", [0.0, 0.0, 0.0], "Cap:1", "Base", [-30.0, -15.0, 10.0], down),
        ("bottom", [0.0, 0.0, 10.0], "Cap:1", "root", [-30.0, -15.0, 10.0], Vec3::new(0.0, 0.0, 1.0)),
        ("Base turned", [0.0, 0.0, 0.0], "Base:1", "root", [20.0, 15.0, 10.0], down),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base block"}));
        run(&mut s, "component.create", json!({"name": "Cap", "parent": "root"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": cap, "body_name": "Cap block"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": turned, "axis": [0, 0, 1], "angle": "180 deg", "translate": [-10, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": active}));
        run(&mut s, "solid.hole", json!({"position": at, "diameter": 4, "depth": 5, "name": "H"}));
        let f = s.doc.find_feature("H").unwrap();
        let participants = f.participants.clone();
        let solidcraft_doc::FeatureKind::Hole { direction, .. } = &f.kind else { panic!("{case}: not a hole") };
        let direction = solidcraft_doc::literal_dir(direction).unwrap();
        let (b, c) = (body_volume(&s, "Base block"), body_volume(&s, "Cap block"));
        // The box's 6 faces, 12 edges and 8 corners, and the hole's wall and floor, its two rims
        // and the wall's seam, and the seam's two ends.
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Cap block"]}))["bodies"][0]["kernel"].clone();
        if participants != ["Cap block"]
            || !near(direction, into)
            || b != BLOCK
            || (c - (BLOCK - bore)).abs() > 1e-6 * BLOCK
            || m != json!({"faces": 8, "edges": 15, "vertices": 10, "shells": 1})
        {
            wrong.push(format!("{case}: participants {participants:?}, direction {direction:?}, Base {b}, Cap {c}, Cap's {m}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A hole picked on a part moved and turned in the assembly, drilled To Object to a point given in
/// the world as the pick is, with the part, the root or another component active (the moves
/// captured or not): it stops at that point, 7 mm into the 10 mm block, as on the part left where
/// it was. The point was read in the part's own frame, missed the part, and the hole went through.
#[test]
fn a_hole_to_a_point_on_a_moved_and_turned_part_stops_there() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    };
    let want = std::f64::consts::PI * 4.0 * 7.0;
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(block, true, placing);
        let v0 = body_volume(&s, "Block");
        run(&mut s, "solid.hole", json!({"position": shown(&frame, 15.0, 10.0, 10.0), "diameter": 4, "to": shown(&frame, 15.0, 10.0, 3.0)}));
        let cut = v0 - body_volume(&s, "Block");
        assert!((cut - want).abs() < 1e-3, "{placing:?}: cut {cut}, want {want}");
    }
}

/// Cap is turned 180° about Z and moved 10 mm along -X: its (x, y, z) is shown at (-x - 10, -y, z).
#[test]
fn a_hole_by_reference_edges_on_a_turned_part_finds_its_edges() {
    let bore = std::f64::consts::PI * 2.0 * 2.0 * 5.0;
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base block"}));
    run(&mut s, "component.create", json!({"name": "Cap", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Cap block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Cap:1", "axis": [0, 0, 1], "angle": "180 deg", "translate": [-10, 0, 0]}));
    let references = json!([{"edge": [-10, -15, 10], "distance": 10}, {"edge": [-30, 0, 10], "distance": 12}]);
    run(&mut s, "solid.hole", json!({"position": [-30, -15, 10], "diameter": 4, "depth": 5, "references": references, "name": "H"}));
    let f = s.doc.find_feature("H").unwrap();
    let solidcraft_doc::FeatureKind::Hole { position, .. } = &f.kind else { panic!("not a hole") };
    assert!(near(position.0, Vec3::new(10.0, 12.0, 10.0)), "{:?}", position.0);
    assert_eq!(body_volume(&s, "Base block"), BLOCK);
    let cap = body_volume(&s, "Cap block");
    assert!((cap - (BLOCK - bore)).abs() < 1e-6 * BLOCK, "{cap}");
}

/// A cylinder and a cone stood on a part moved and turned in the assembly, placed by reference
/// edges or by a reference circle picked where the part is shown, and a hole put on the centre of
/// a reference circle there, with the part active (the moves captured or not): the edges and the
/// circle are found, and each lands where the same picks put it on the part left where it was.
/// The 30 x 20 x 10 block has a 6 mm hole at (8, 10); a peg 2 mm in radius and 5 tall stands on
/// its top 6 mm from the front edge and 9 mm from the left one, or on the hole's centre; a 10 mm
/// counterbore 3 deep on the hole takes pi (5^2 - 3^2) 3 mm3.
#[test]
fn reference_edges_and_circles_on_a_moved_and_turned_part_are_found() {
    let drilled = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(s, "solid.hole", json!({"position": [8, 10, 10], "diameter": 6}));
    };
    for captured in [true, false] {
        for cmd in ["solid.cylinder", "solid.cone"] {
            for (by_circle, centre) in [(false, Vec3::new(9.0, 6.0, 10.0)), (true, Vec3::new(8.0, 10.0, 10.0))] {
                let (mut s, frame) = turned_part(drilled, true, (Active::Part, captured));
                let up = solidcraft_doc::apply_vector(&frame, Vec3::Z);
                let references = if by_circle {
                    json!([{"circle": shown(&frame, 11.0, 10.0, 10.0)}])
                } else {
                    json!([{"edge": shown(&frame, 15.0, 0.0, 10.0), "distance": 6}, {"edge": shown(&frame, 0.0, 10.0, 10.0), "distance": 9}])
                };
                let p = json!({"base": shown(&frame, 20.0, 12.0, 10.0), "radius": 2, "height": 5, "axis": [up.x, up.y, up.z],
                    "operation": "new", "body_name": "Peg", "references": references});
                run(&mut s, cmd, p);
                let (lo, hi) = own_bounds(&s, "Peg");
                let foot = Vec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z);
                assert!(foot.dist(centre) < 1e-3 && (hi.z - 15.0).abs() < 1e-3, "{cmd}, circle {by_circle}, captured {captured}: {lo:?} {hi:?}");
            }
        }
        let (mut s, frame) = turned_part(drilled, true, (Active::Part, captured));
        let v0 = body_volume(&s, "Block");
        let p = json!({"position": shown(&frame, 20.0, 12.0, 10.0), "diameter": 10, "depth": 3, "references": [{"circle": shown(&frame, 11.0, 10.0, 10.0)}]});
        run(&mut s, "solid.hole", p);
        let cut = v0 - body_volume(&s, "Block");
        let want = std::f64::consts::PI * (25.0 - 9.0) * 3.0;
        assert!((cut - want).abs() < 1e-3, "hole on a reference circle, captured {captured}: cut {cut}, want {want}");
    }
}

/// Edit Feature on the pegs and the counterbore of
/// `reference_edges_and_circles_on_a_moved_and_turned_part_are_found`: a peg made 8 tall instead
/// of 5, and the counterbore 4 deep instead of 3, stay on their centres, whether the window gives
/// each reference back where the part is shown or, finding it nowhere in the world, at its saved
/// point in the part's own frame. The deeper counterbore takes pi (5^2 - 3^2) 4 mm3.
#[test]
fn editing_a_peg_or_a_hole_on_references_on_a_moved_and_turned_part_keeps_its_centre() {
    let drilled = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(s, "solid.hole", json!({"position": [8, 10, 10], "diameter": 6}));
    };
    // What Edit Feature sends for each saved reference: `at` gives its point.
    let sent = |r: &solidcraft_doc::HoleReference, at: Value| match &r.circle {
        Some(o) => json!({"circle": at, "offset": [o.x.to_string(), o.y.to_string()]}),
        None => json!({"edge": at, "distance": r.distance.to_string()}),
    };
    let saved = |s: &Session, name: &str| s.doc.find_feature(name).map(|f| f.kind.clone()).unwrap_or_else(|| panic!("no feature {name}"));
    for captured in [true, false] {
        for saved_points in [false, true] {
            for (by_circle, centre) in [(false, Vec3::new(9.0, 6.0, 10.0)), (true, Vec3::new(8.0, 10.0, 10.0))] {
                let (mut s, frame) = turned_part(drilled, true, (Active::Part, captured));
                let up = solidcraft_doc::apply_vector(&frame, Vec3::Z);
                let shown_refs = if by_circle {
                    vec![shown(&frame, 11.0, 10.0, 10.0)]
                } else {
                    vec![shown(&frame, 15.0, 0.0, 10.0), shown(&frame, 0.0, 10.0, 10.0)]
                };
                let references = if by_circle {
                    json!([{"circle": shown_refs[0]}])
                } else {
                    json!([{"edge": shown_refs[0], "distance": 6}, {"edge": shown_refs[1], "distance": 9}])
                };
                let p = json!({"base": shown(&frame, 20.0, 12.0, 10.0), "radius": 2, "height": 5, "axis": [up.x, up.y, up.z],
                    "operation": "new", "body_name": "Peg", "name": "Peg", "references": references});
                run(&mut s, "solid.cylinder", p);
                let solidcraft_doc::FeatureKind::Cylinder { base, axis, references, .. } = saved(&s, "Peg") else { panic!("Peg is no cylinder") };
                let back: Vec<Value> = references
                    .iter()
                    .zip(&shown_refs)
                    .map(|(r, world)| sent(r, if saved_points { json!([r.edge.0.x, r.edge.0.y, r.edge.0.z]) } else { world.clone() }))
                    .collect();
                let params = json!({"base": serde_json::to_value(&base).unwrap(), "axis": serde_json::to_value(&axis).unwrap(), "radius": 2, "height": 8,
                    "operation": "new", "body_name": "Peg", "references": back});
                run(&mut s, "timeline.redefine", json!({"feature": "Peg", "command": "solid.cylinder", "params": params}));
                let (lo, hi) = own_bounds(&s, "Peg");
                let foot = Vec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z);
                assert!(
                    foot.dist(centre) < 1e-3 && (hi.z - 18.0).abs() < 1e-3,
                    "circle {by_circle}, saved points {saved_points}, captured {captured}: {lo:?} {hi:?}"
                );
            }
            let (mut s, frame) = turned_part(drilled, true, (Active::Part, captured));
            let circle = shown(&frame, 11.0, 10.0, 10.0);
            let p = json!({"position": shown(&frame, 20.0, 12.0, 10.0), "diameter": 10, "depth": 3, "name": "Counterbore",
                "references": [{"circle": circle}]});
            run(&mut s, "solid.hole", p);
            let v0 = body_volume(&s, "Block");
            let solidcraft_doc::FeatureKind::Hole { references, .. } = saved(&s, "Counterbore") else { panic!("Counterbore is no hole") };
            let back: Vec<Value> =
                references.iter().map(|r| sent(r, if saved_points { json!([r.edge.0.x, r.edge.0.y, r.edge.0.z]) } else { circle.clone() })).collect();
            let params = json!({"position": shown(&frame, 20.0, 12.0, 10.0), "diameter": 10, "depth": 4, "references": back});
            run(&mut s, "timeline.redefine", json!({"feature": "Counterbore", "command": "solid.hole", "params": params}));
            let cut = v0 - body_volume(&s, "Block");
            let more = std::f64::consts::PI * (25.0 - 9.0) * 1.0;
            assert!((cut - more).abs() < 1e-3, "hole edited, saved points {saved_points}, captured {captured}: cut {cut} more, want {more}");
        }
    }
}

/// Where the edges of two parts lie in one place in the world, a pick without `body` is refused,
/// naming both; with `body`, or a pick's own `body`, the named part is cut.
#[test]
fn edge_picks_where_two_parts_meet_name_both() {
    for (case, cap_z, moved) in [("v2 unplaced", 0.0, [0.0; 3]), ("v3 moved", 50.0, [0.0, 0.0, -50.0])] {
        for (id, size) in [("solid.chamfer", "distance"), ("solid.fillet", "radius")] {
            let mut s = two_parts(cap_z, moved);
            let err = refused(&mut s, id, json!({"edges": [[20, 0, 0]], size: 1}));
            assert!(
                err.contains("[20, 0, 0] lies on edges of 2 bodies, Base block and Cap block") && err.contains("with `body`"),
                "{case} {id}: {err}"
            );
            assert!(!err.contains("hidden"), "{err}");
            assert_eq!((body_volume(&s, "Base block"), body_volume(&s, "Cap block")), (BLOCK, BLOCK));
        }
        let mut s = two_parts(cap_z, moved);
        run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1, "body": "Cap block"}));
        assert!((body_volume(&s, "Cap block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Base block") == BLOCK, "{case}");
        let mut s = two_parts(cap_z, moved);
        run(&mut s, "solid.chamfer", json!({"edges": [{"point": [20, 0, 0], "body": "Cap block"}], "distance": 1}));
        assert!((body_volume(&s, "Cap block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Base block") == BLOCK, "{case}");
        assert_eq!(blend_body(&s).as_deref(), Some("Cap block"), "{case}");
    }
}

/// The lower block's outer bottom edge, with a hidden upper block placed under it: that block's
/// top edge lies there too, so the pick is refused and the message says it is hidden. A lower
/// block's edge whose only twin is in the upper block's own frame is cut.
#[test]
fn edge_picks_beside_a_hidden_placement_name_it() {
    let (mut s, under) = lower_and_uppers();
    run(&mut s, "browser.visibility", json!({"visible": false, "paths": [[under]]}));
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}));
    assert!(
        err.contains("lies on edges of 2 bodies, Lower block and Upper block (Upper:2)") && err.contains("(Upper block (Upper:2) is hidden)"),
        "{err}"
    );
    run(&mut s, "browser.visibility", json!({"visible": true, "paths": [[under]]}));
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}));
    assert!(err.contains("Lower block and Upper block (Upper:2)") && !err.contains("hidden"), "{err}");
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1, "body": "Lower block"}));
    assert!((body_volume(&s, "Lower block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Upper block") == 2400.0);
    // Upper:2 out of the way: the lower block's bottom left edge has a twin only in Upper's frame.
    let (mut s, under) = lower_and_uppers();
    run(&mut s, "occurrence.move", json!({"occurrence": under, "space": "world", "translate": [0, 0, -100]}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 15, 0]], "distance": 1}));
    assert_eq!(blend_body(&s).as_deref(), Some("Lower block"));
    assert!((body_volume(&s, "Lower block") - (BLOCK - 15.0)).abs() < 1e-3 * CUT && body_volume(&s, "Upper block") == 2400.0);
}

/// The lower block's top edge, where the upper block on it has its bottom edges, is refused
/// naming both; `body` cuts either. A second lower block placed on the upper one meets it at the
/// upper block's top edges likewise.
#[test]
fn edge_picks_on_a_top_edge_under_another_part_name_both() {
    let (mut s, _) = lower_and_uppers();
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 1}));
    assert!(err.contains("[20, 0, 10] lies on edges of 2 bodies, Lower block and Upper block:"), "{err}");
    for (body, lower, upper) in [("Lower block", BLOCK - CUT, 2400.0), ("Upper block", BLOCK, 2400.0 - CUT)] {
        let (mut s, _) = lower_and_uppers();
        run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 1, "body": body}));
        let (b, c) = (body_volume(&s, "Lower block"), body_volume(&s, "Upper block"));
        assert!((b - lower).abs() < 1e-3 * CUT && (c - upper).abs() < 1e-3 * CUT, "{body}: Lower {b}, Upper {c}");
    }
    let (mut s, _) = lower_and_uppers();
    let stacked = run(&mut s, "occurrence.copy", json!({"component": "Lower"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": stacked, "space": "world", "translate": [0, 0, 12]}));
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 12]], "distance": 1}));
    assert!(err.contains("[20, 0, 12] lies on edges of 2 bodies, Upper block and Lower block (Lower:2):"), "{err}");
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 12]], "distance": 1, "body": "Lower block (Lower:2)"}));
    assert_eq!(blend_body(&s).as_deref(), Some("Lower block"));
    assert_eq!(blend_edges(&s), vec![Vec3::new(20.0, 0.0, 0.0)]);
    assert!((body_volume(&s, "Lower block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Upper block") == 2400.0);
}

/// A block's top edge inside the bottom face of a plate placed on it: the block alone has an edge
/// there.
#[test]
fn an_edge_inside_another_parts_face_is_picked() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Lower"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Lower block"}));
    run(&mut s, "component.create", json!({"name": "Plate", "parent": "root"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 2, "corner": [-30, -35, 0], "body_name": "Plate block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Plate:1", "translate": [0, 0, 10]}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 1}));
    assert_eq!(blend_body(&s).as_deref(), Some("Lower block"));
    assert!((body_volume(&s, "Lower block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Plate block") == 20000.0);
}

/// Round edges of two parts in one place: a pick a little inside them, as a click on the drawn
/// edge lands, is refused naming both. A disc edge 0.2 mm out is another edge.
#[test]
fn coincident_round_edges_of_two_parts_are_refused() {
    let parts = |b_radius: f64| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "A"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "body_name": "A rod"}));
        run(&mut s, "component.create", json!({"name": "B", "parent": "root"}));
        run(&mut s, "solid.cylinder", json!({"radius": b_radius, "height": 2, "body_name": "B disc"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [0, 0, 10]}));
        s
    };
    let pi = std::f64::consts::PI;
    let disc = |r: f64| pi * r * r * 2.0;
    // A round of radius 1 on the rod's top edge, radius 10: its section's area at its centroid's
    // radius.
    let (a, c) = (1.0 - pi / 4.0, (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi)));
    let rounded = pi * 100.0 * 10.0 - a * 2.0 * pi * (10.0 - c);
    let mut s = parts(10.0);
    let err = refused(&mut s, "solid.fillet", json!({"edges": [[0, 9.98, 10]], "radius": 1}));
    assert!(err.contains("lies on edges of 2 bodies, A rod and B disc"), "{err}");
    for pick in [[0.0, 9.98, 10.0], [0.0, 10.0, 10.0]] {
        let mut s = parts(10.2);
        run(&mut s, "solid.fillet", json!({"edges": [pick], "radius": 1}));
        assert_eq!(blend_body(&s).as_deref(), Some("A rod"), "{pick:?}");
        let (v, b) = (body_volume(&s, "A rod"), body_volume(&s, "B disc"));
        assert!((v - rounded).abs() < 2e-4 * rounded && (b - disc(10.2)).abs() < 1e-6 * b, "{pick:?}: {v} vs {rounded}, {b}");
    }
}

/// #21216: a loft's face sections on two parts placed apart, picked in the world without `body`.
/// Base's top (z = 10) to Cap's bottom (z = 50), and to Cap's top (z = 60), which is the same
/// point as Base's top in its part's frame: each section is the face under its own pick.
#[test]
fn loft_face_sections_on_two_parts_are_each_the_face_under_its_pick() {
    for top in [50.0, 60.0] {
        let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
        run(&mut s, "solid.loft", json!({"sections": [{"face": [20, 15, 10]}, {"face": [20, 15, top]}], "body_name": "Neck"}));
        let (lo, hi) = world_bbox(&s, "Neck");
        assert!(near(lo, Vec3::new(0.0, 0.0, 10.0)) && near(hi, Vec3::new(40.0, 30.0, top)), "{top}: {lo:?} {hi:?}");
        assert!((body_volume(&s, "Neck") - 1200.0 * (top - 10.0)).abs() < 1e-6, "{top}: {}", body_volume(&s, "Neck"));
    }
}

/// Two picks at one point of their parts' frames, on two parts, in one command: each is looked
/// up where it was picked, and as the feature keeps one body or none, it is refused.
#[test]
fn two_picks_at_one_point_of_two_parts_frames_are_refused() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0], [20, 0, 50]], "distance": 1}));
    assert!(err.contains("the picks lie on 2 bodies, Base block and Cap block") && err.contains("in a command of its own"), "{err}");
    assert_eq!((body_volume(&s, "Base block"), body_volume(&s, "Cap block")), (BLOCK, BLOCK));
}

/// One part placed twice: its edge picked through both placements, or through two placements in
/// one place, is one edge of one body.
#[test]
fn one_edge_of_two_placements_is_one_edge() {
    for (offset, edges) in [
        ([0.0, 40.0, 0.0], json!([[20, 0, 0], [20, 40, 0]])),
        ([0.0; 3], json!([[20, 0, 0]])),
        // Overlapping along the edge: the pick is at x 25 of one placement and x 15 of the other.
        ([10.0, 0.0, 0.0], json!([[25, 0, 0]])),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Pin"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Pin block"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let copy = run(&mut s, "occurrence.copy", json!({"component": "Pin"}))["occurrence"].as_u64().unwrap();
        if offset != [0.0; 3] {
            run(&mut s, "occurrence.move", json!({"occurrence": copy, "space": "world", "translate": offset}));
        }
        run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 1}));
        assert!((body_volume(&s, "Pin block") - (BLOCK - CUT)).abs() < 1e-3 * CUT, "{offset:?}: {}", body_volume(&s, "Pin block"));
        assert!((volume(&mut s) - 2.0 * (BLOCK - CUT)).abs() < 2e-3 * CUT, "{offset:?}");
        assert_eq!(blend_body(&s), None, "one body in the model");
    }
}

/// An edge given by body and index keeps its body on the feature.
#[test]
fn an_edge_by_index_keeps_its_body() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    let tol = 1e-3_f64.max(s.model.state().body("Base block").unwrap().body.size() * 2e-3);
    let edges = s.model.state().body("Base block").unwrap().body.edges(tol).unwrap();
    let index = edges.iter().position(|e| e.mid.dist(Vec3::new(20.0, 0.0, 0.0)) < 1e-6).unwrap();
    run(&mut s, "solid.chamfer", json!({"edges": [{"body": "Base block", "index": index}], "distance": 1}));
    assert_eq!(blend_body(&s).as_deref(), Some("Base block"));
    assert!((body_volume(&s, "Base block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Cap block") == BLOCK);
}

/// A pick 0.42 mm off a moved part's edge, beyond the faces the placement is found by, is still
/// looked up where it was picked: another part's edge there in its own frame is not in the way.
#[test]
fn a_pick_beside_an_edge_is_looked_up_where_it_was_picked() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    run(&mut s, "solid.chamfer", json!({"edges": [[20, -0.3, -0.3]], "distance": 1}));
    assert_eq!(blend_body(&s).as_deref(), Some("Base block"));
    assert!((body_volume(&s, "Base block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Cap block") == BLOCK);
}

/// A chamfer of a moved part, found by a world pick, stays on that part through an edit of
/// the other part, a recompute, undo and redo, and Edit Feature.
#[test]
fn a_blend_found_by_a_world_pick_keeps_its_part() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 50]], "distance": 1, "name": "Edge"}));
    let check = |s: &Session, base: f64, cap: f64, step: &str| {
        let (b, c) = (body_volume(s, "Base block"), body_volume(s, "Cap block"));
        assert!((b - base).abs() < 1e-3 * CUT && (c - cap).abs() < 1e-3 * CUT, "{step}: Base {b}, Cap {c}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{step}: {:?}", s.model.results);
    };
    check(&s, BLOCK, BLOCK - CUT, "made");
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"length": "50"}}));
    check(&s, 15000.0, BLOCK - CUT, "Base edited");
    run(&mut s, "timeline.compute_all", json!({}));
    check(&s, 15000.0, BLOCK - CUT, "computed");
    run(&mut s, "edit.undo", json!({}));
    check(&s, BLOCK, BLOCK - CUT, "undone");
    run(&mut s, "edit.redo", json!({}));
    check(&s, 15000.0, BLOCK - CUT, "redone");
    run(&mut s, "timeline.redefine", json!({"feature": "Edge", "command": "solid.chamfer", "params": {"edges": [[20, 0, 50]], "distance": 2}}));
    check(&s, 15000.0, BLOCK - 4.0 * CUT, "redefined");
    assert_eq!(blend_body(&s).as_deref(), Some("Cap block"));
}

/// Edit Feature of a Delete Face in a moved component sends its face picks in the world, as
/// the dialog shows them; they map into the component's frame like Offset Faces' (#17120).
#[test]
fn a_delete_face_in_a_moved_part_redefines_from_world_picks() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 10, -1], "radius": 3, "height": 12, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Drill"], "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 40, 0]}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "face.delete", json!({"faces": [[13, 50, 5]], "body": "Block", "name": "Unhole"}));
    let solid = 20.0 * 20.0 * 10.0;
    assert!((body_volume(&s, "Block") - solid).abs() < 1e-6 * solid, "made: {}", body_volume(&s, "Block"));
    run(&mut s, "timeline.redefine", json!({"feature": "Unhole", "command": "face.delete", "params": {"faces": [[13, 50, 5]], "body": "Block"}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((body_volume(&s, "Block") - solid).abs() < 1e-6 * solid, "redefined: {}", body_volume(&s, "Block"));
}

/// A corner of a moved part is refused at the point picked, in the world.
#[test]
fn a_corner_of_a_moved_part_is_refused_where_it_was_picked() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[0, 0, 50]], "distance": 1}));
    assert!(err.contains("[0, 0, 50] is where 3 edges meet"), "{err}");
}

/// Picks far out, or overflowing a placement, in a design with moved parts are refused.
#[test]
fn hostile_edge_picks_in_a_placed_design_are_refused() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    for pick in [json!([1e300, 0, 0]), json!([1.7e308, -1.7e308, 1.7e308]), json!([[1e300, 0, 0]])] {
        let err = s.execute("solid.chamfer", &json!({"edges": [pick], "distance": 1})).expect_err("refused");
        assert!(matches!(err, crate::EngineError::BadParams { .. }), "{pick}: {err}");
    }
    assert_eq!((body_volume(&s, "Base block"), body_volume(&s, "Cap block")), (BLOCK, BLOCK));
}

/// The index of the edge of `body` whose midpoint is `mid`.
fn edge_index(s: &Session, body: &str, mid: Vec3) -> usize {
    let b = s.model.state().body(body).unwrap().body.clone();
    let edges = b.edges(1e-3_f64.max(b.size() * 2e-3)).unwrap();
    edges.iter().position(|e| e.mid.dist(mid) < 1e-6).unwrap()
}

/// A pick's own `body` must exist and agree with the feature's `body`: the feature keeps one
/// body, and the pick is found on its own.
#[test]
fn a_picks_own_body_must_agree_with_body() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    let index = edge_index(&s, "Cap block", Vec3::new(20.0, 0.0, 0.0));
    for edge in [json!({"point": [20, 0, 50], "body": "Cap block"}), json!({"body": "Cap block", "index": index})] {
        let err = refused(&mut s, "solid.chamfer", json!({"edges": [edge], "body": "Base block", "distance": 1}));
        assert!(err.contains("an edge names `Cap block`, but `body` is `Base block`: give one"), "{edge}: {err}");
    }
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [{"point": [20, 0, 0], "body": "Nobody"}], "distance": 1}));
    assert!(err.contains("no body `Nobody`"), "{err}");
    assert_eq!((body_volume(&s, "Base block"), body_volume(&s, "Cap block")), (BLOCK, BLOCK));
    run(&mut s, "solid.chamfer", json!({"edges": [{"point": [20, 0, 50], "body": "Cap block"}], "body": "Cap block", "distance": 1}));
    assert!((body_volume(&s, "Cap block") - (BLOCK - CUT)).abs() < 1e-3 * CUT && body_volume(&s, "Base block") == BLOCK);
}

/// Press Pull on an edge is a fillet: where two parts meet it is refused naming both, and
/// `body`, by its own name or a placement's, rounds that part.
#[test]
fn press_pull_on_an_edge_where_two_parts_meet_takes_body() {
    let round = (1.0 - std::f64::consts::PI / 4.0) * 40.0;
    let mut s = two_parts(50.0, [0.0, 0.0, -50.0]);
    let err = refused(&mut s, "solid.press_pull", json!({"edges": [[20, 0, 0]], "distance": 1}));
    assert!(err.contains("[20, 0, 0] lies on edges of 2 bodies, Base block and Cap block: name the one to round with `body`"), "{err}");
    run(&mut s, "solid.press_pull", json!({"edges": [[20, 0, 0]], "distance": 1, "body": "Cap block"}));
    assert_eq!(blend_body(&s).as_deref(), Some("Cap block"));
    assert!((body_volume(&s, "Cap block") - (BLOCK - round)).abs() < 1e-3 * CUT && body_volume(&s, "Base block") == BLOCK);
    let (mut s, _) = lower_and_uppers();
    let stacked = run(&mut s, "occurrence.copy", json!({"component": "Lower"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": stacked, "space": "world", "translate": [0, 0, 12]}));
    run(&mut s, "solid.press_pull", json!({"edges": [[20, 0, 12]], "distance": 1, "body": "Lower block (Lower:2)"}));
    assert_eq!(blend_body(&s).as_deref(), Some("Lower block"));
    assert_eq!(blend_edges(&s), vec![Vec3::new(20.0, 0.0, 0.0)]);
    assert!((body_volume(&s, "Lower block") - (BLOCK - round)).abs() < 1e-3 * CUT && body_volume(&s, "Upper block") == 2400.0);
}

/// A body offset squashed flat, as only a hostile file has, leaves no placement to look a pick
/// up through: the pick is looked up in the body's own frame, so one far from every edge is
/// refused and one on an edge is cut.
#[test]
fn edge_picks_with_no_placement_to_look_through_are_checked() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Box"}));
    let mut flat = solidcraft_doc::IDENTITY;
    flat[2][2] = 0.0;
    s.doc_mut().body_offsets.insert("Box".into(), flat);
    let err = refused(&mut s, "solid.chamfer", json!({"edges": [[20, 15, 10]], "distance": 1}));
    assert!(err.contains("no edge at [20, 15, 10]"), "{err}");
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 0]], "distance": 1}));
    assert!((body_volume(&s, "Box") - (BLOCK - CUT)).abs() < 1e-3 * CUT, "{}", body_volume(&s, "Box"));
}

/// A sketch (and a construction plane) picked on another component's origin follows that
/// component: the reference is saved as the placement's datum, not as a world plane frozen
/// where the component was when it was picked (#7313).
#[test]
fn cross_component_sketch_refs_follow_the_component() {
    use solidcraft_doc::construct::DatumItem;
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    let (parent, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [100, 0, 0]}));
    let child = run(&mut s, "component.create", json!({"name": "Child", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": child, "translate": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": parent, "translate": [50, 0, 0]}));
    // A sketch on the child's XY in its first placement, and a plane offset from the same plane.
    let plane = crate::origins::key(&[first, child], "XY");
    let sid = run(&mut s, "sketch.create", json!({"plane": plane, "name": "On child"}))["sketch"].as_u64().unwrap();
    let f = s.doc.feature(sid).unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Datum { datum }, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(datum.item, DatumItem::XY);
    assert_eq!(datum.path, vec![first, child]);
    run(&mut s, "construct.plane.offset", json!({"base": plane, "offset": "5 mm", "name": "Off child"}));
    // The sketch is where the child's XY is, and it follows the child when it moves.
    let sketch_plane = |s: &Session| s.world_state().unwrap().sketch(sid).unwrap().plane;
    assert!(near(sketch_plane(&s).origin, Vec3::new(120.0, 0.0, 0.0)), "{:?}", sketch_plane(&s));
    run(&mut s, "occurrence.move", json!({"occurrence": child, "translate": [10, 0, 0]}));
    assert!(near(sketch_plane(&s).origin, Vec3::new(130.0, 0.0, 0.0)), "{:?}", sketch_plane(&s));
    // The offset plane, built on the datum, follows the move too - offset and all.
    let (_, _, off) = crate::view::construction_planes(&s).into_iter().find(|(_, n, _)| n == "Off child").unwrap();
    assert!(near(off.origin, Vec3::new(130.0, 0.0, 5.0)), "{off:?}");
}

/// #8192: a plane whose origin is length expressions, made in an active component that is moved
/// and turned, is written in that component's frame still as expressions, so the sketch sits at
/// the world point the expressions give and follows the parameter.
#[test]
fn a_plane_origin_given_as_expressions_maps_into_a_moved_and_turned_component() {
    let mut s = block_in_component();
    run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "C:1", "translate": [100, 0, 0], "space": "world"}));
    run(&mut s, "parameters.add", json!({"name": "station", "expression": "10 mm"}));
    run(&mut s, "component.activate", json!({"component": "C"}));
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": ["station", 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    // The first sketch point is the plane's origin, in the world.
    for (station, expected) in [("10 mm", Vec3::new(10.0, 0.0, 0.0)), ("20 mm", Vec3::new(20.0, 0.0, 0.0))] {
        run(&mut s, "parameters.change", json!({"name": "station", "expression": station}));
        let world = sketch_world_points(&mut s, "S");
        assert!(world.iter().any(|p| near(*p, expected)), "station {station}: {world:?}");
    }
}

/// A mirror or pattern in the root of a cut drawn in the root lands, in a body of a component
/// placed turned 180° about Z and lifted 20 mm, where the copy is shown, as the cut itself does
/// (#19451): its tools are made in the root's frame and taken into that body's frame. They were
/// used as they were, in the body's own frame, and cut a pocket at the copy's place turned about
/// the component's axis, through the whole body. Two 40 x 40 x 10 boxes, A unplaced and B placed so,
/// a 6 x 5 cut down from z = 25 at x 1..7, y 5..10 through both: it takes 300 mm³ of A and the top
/// 5 mm of B, 150 mm³.
#[test]
fn a_mirror_or_pattern_of_a_root_cut_lands_where_shown_in_a_placed_component() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "BoxA"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "BoxB"}));
        for (c, b) in [("A", "BoxA"), ("B", "BoxB")] {
            run(&mut s, "component.create", json!({"name": c, "parent": "root", "activate": false}));
            run(&mut s, "component.move_bodies", json!({"bodies": [b], "component": c}));
        }
        let turn = json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0], "translate": [0, 0, 20]});
        run(&mut s, "occurrence.move", turn);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 25, "name": "CutSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 5], "p1": [7, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        let cut =
            json!({"distance": 10, "through_all": true, "direction": "negative", "operation": "cut", "targets": ["BoxA", "BoxB"], "name": "Cut"});
        run(&mut s, "solid.extrude", cut);
        s
    };
    let body_volume = |s: &Session, name: &str| {
        let state = s.model.state();
        solidcraft_kernel::measure(&state.body(name).unwrap_or_else(|| panic!("{name}")).body).unwrap().volume
    };
    let faces = |s: &Session, name: &str| s.model.state().body(name).map_or(0, |b| b.body.face_count());
    // Mirrored across x = 5: the copy is at x 3..9, so each body loses x 1..9 (A 400, B 200 mm³),
    // and B keeps one pocket (11 faces). The copy used in B's own frame cut a second pocket, at
    // x -9..-3, through the whole of B (B 15550 mm³, 15 faces).
    let mut s = setup();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    run(&mut s, "solid.mirror", json!({"features": ["Cut"], "plane": "MirrorPlane", "name": "Mirror"}));
    assert!((body_volume(&s, "BoxA") - 15600.0).abs() < 1e-6, "{}", body_volume(&s, "BoxA"));
    assert!((body_volume(&s, "BoxB") - 15800.0).abs() < 1e-6, "{}", body_volume(&s, "BoxB"));
    assert_eq!(faces(&s, "BoxB"), 11);
    // Moving B's occurrence after the mirror gives what mirroring after the move gives, not the
    // mirror's earlier result from the cache: 10 mm along -x takes B clear of the copy.
    let moved = json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": "0 deg", "origin": [0, 0, 0], "translate": [-10, 0, 0]});
    run(&mut s, "occurrence.move", moved.clone());
    let later = body_volume(&s, "BoxB");
    let mut first = setup();
    run(&mut first, "occurrence.move", moved);
    run(&mut first, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    run(&mut first, "solid.mirror", json!({"features": ["Cut"], "plane": "MirrorPlane", "name": "Mirror"}));
    let moved_first = body_volume(&first, "BoxB");
    assert!((later - moved_first).abs() < 1e-6 && (later - 15800.0).abs() > 1.0, "moved after {later}, before {moved_first}");
    // Patterned 10 mm along -y: the copy is at y -5..0, apart from the cut (A 600, B 300 mm³).
    let mut s = setup();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Cut"], "dir1": [0, -1, 0], "count1": 2, "spacing1": 10, "name": "Pat"}));
    assert!((body_volume(&s, "BoxA") - 15400.0).abs() < 1e-6, "{}", body_volume(&s, "BoxA"));
    assert!((body_volume(&s, "BoxB") - 15700.0).abs() < 1e-6, "{}", body_volume(&s, "BoxB"));
}

/// #21156: a root cut naming a body of a placed part, that splits it in two, leaves both pieces
/// where the part is shown. The piece past the first took the cut's own component, the root, so
/// it was drawn at the part's unplaced place. Part lifted 20 mm; Base 40 × 40 × 10 at x −10..30;
/// a 4 mm slot at x 8..12 through it leaves two 7,200 mm³ pieces, x −10..8 and x 12..30, z 20..30.
#[test]
fn a_root_cut_splitting_a_placed_parts_body_leaves_both_pieces_where_the_part_is() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "Base"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let lift = json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "0 deg", "origin": [0, 0, 0], "translate": [0, 0, 20]});
    run(&mut s, "occurrence.move", lift);
    run(&mut s, "component.capture_position", json!({}));
    let slot = json!({"length": 4, "width": 60, "height": 20, "corner": [8, -30, 15], "operation": "cut", "targets": ["Base"], "name": "Slot"});
    run(&mut s, "solid.box", slot);
    let part = s.doc.components.iter().find(|c| c.name == "Part").map(|c| c.id).expect("Part");
    let state = s.model.state();
    let pieces: Vec<_> = state.bodies.iter().filter(|b| b.name.starts_with("Base")).map(|b| b.name.clone()).collect();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let mut xs = Vec::new();
    for name in &pieces {
        let v = body_volume(&s, name);
        assert!((v - 7200.0).abs() < 1e-6, "{name}: {v} mm³");
        assert_eq!(s.doc.model_body_component(state.body(name).unwrap()), part, "{name} belongs to Part");
        let (min, max) = world_bbox(&s, name);
        assert!((min.z - 20.0).abs() < 1e-6 && (max.z - 30.0).abs() < 1e-6, "{name} is at z {}..{}, not where Part is", min.z, max.z);
        xs.push((min.x.round(), max.x.round()));
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(xs, [(-10.0, 8.0), (12.0, 30.0)]);
}

/// Adding primitives after a Combine (which marks `placement_local` false) evaluates the timeline
/// once per command instead of twice, skips `param_rename_from` when feature counts differ, and
/// avoids building `world_state()` in `frames::to_local` for identity active-frame primitives
/// while still mapping primitives accurately inside a moved component.
#[test]
fn adding_primitives_after_combine_evaluates_once_and_skips_world_placement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 0, 0], "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"]}));
    run(&mut s, "component.create", json!({"name": "Moved", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "body_name": "M0"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Moved:1", "translate": [100, 0, 0]}));
    assert!(super::placed(&s));

    for k in 0..5 {
        let prev_doc = s.doc.clone();
        let evals_before = s.evaluations;
        let cyl = json!({"radius": 2, "height": 10, "base": [0, 30 + k * 15, 0], "axis": "Z", "body_name": format!("Pin {k}")});
        assert!(super::to_local(&s, "solid.cylinder", &cyl).unwrap().is_none());
        assert!(s.cached_world_state().is_none(), "identity active-frame primitive must not build world_state in to_local");
        run(&mut s, "solid.cylinder", cyl);
        assert_eq!(s.evaluations, evals_before + 1, "step {k}: add_feature must evaluate once, not twice");
        assert!(s.doc.param_rename_from(&prev_doc).is_none());
    }

    // Inside the moved component, `to_local` maps world coordinates without building `world_state()`.
    run(&mut s, "component.activate", json!({"component": "Moved"}));
    assert!(s.cached_world_state().is_none());
    let moved_cyl = json!({"radius": 2, "height": 10, "base": [110, 20, 0], "axis": "Z", "body_name": "MovedPin"});
    let mapped = super::to_local(&s, "solid.cylinder", &moved_cyl).unwrap().expect("moved active component maps base");
    assert!(s.cached_world_state().is_none(), "active-frame-only primitive must not force world_state");
    assert_eq!(mapped["base"], json!([10.0, 20.0, 0.0]));
    run(&mut s, "solid.cylinder", moved_cyl);
    let world = s.world_state().unwrap();
    let moved_pin = world.body("MovedPin").expect("MovedPin body");
    let center = solidcraft_doc::kernel::measure_mass(&moved_pin.body).unwrap().centroid;
    assert!((center.x - 110.0).abs() < 1e-6 && (center.y - 20.0).abs() < 1e-6 && (center.z - 5.0).abs() < 1e-6, "{center:?}");
}

/// `Session::already_refreshed` must not skip a post-command refresh while an import check is
/// still running or has finished without being settled yet.
#[test]
fn already_refreshed_is_guarded_against_pending_and_unsettled_import_checks() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    let fid = s.doc.features[0].id;
    s.refresh();
    assert!(s.already_refreshed());

    // A running import check attached after a refresh invalidates refresh reuse both while
    // running and once it finishes with an unsettled issue.
    let end = s.model.running_import_check_for_tests(fid);
    assert!(s.model.checking_imports());
    assert!(s.model.has_pending_import_checks());
    assert!(!s.already_refreshed(), "running import check must prevent refresh reuse");
    end(vec![solidcraft_doc::kernel::ImportIssue {
        kind: solidcraft_doc::kernel::IssueKind::NeedsRepair,
        item: None,
        part: "A".into(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "solid 'A': needs repair".into(),
    }]);
    assert!(!s.model.checking_imports());
    assert!(s.model.has_pending_import_checks(), "unsettled import issue must keep import checks pending");
    assert!(!s.already_refreshed(), "ended but unsettled import check must prevent refresh reuse");

    // Refreshing settles the check's findings and restores refresh reuse.
    s.refresh();
    assert!(!s.model.has_pending_import_checks());
    assert!(s.already_refreshed());
    assert!(s.model.result(fid).and_then(|r| r.warning.as_deref()).is_some_and(|w| w.contains("needs repair")));

    // A refresh that completes while an import check is still running does not record
    // `refreshed_doc`, so even a clean completion afterward does not falsely skip a refresh.
    let end2 = s.model.running_import_check_for_tests(fid);
    s.refresh();
    assert!(!s.already_refreshed());
    end2(Vec::new());
    assert!(!s.already_refreshed());
    s.refresh();
    assert!(s.already_refreshed());
}

/// Storing solved sketch points after a refresh replaces the document with the same evaluated
/// model. The command's end must not evaluate the timeline again for that document.
#[test]
fn a_stored_solved_sketch_keeps_the_refresh_current() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    s.refresh();
    assert!(s.already_refreshed());
    let before = std::sync::Arc::as_ptr(&s.doc) as usize;
    let stored = (*s.doc).clone();
    s.doc = std::sync::Arc::new(stored);
    assert!(!s.already_refreshed(), "a new document is not the refreshed one");
    s.model.refingerprint_shared(&s.doc, 0);
    s.keep_refreshed_doc(before);
    assert!(s.already_refreshed(), "the model already holds the solved sketch");
}

/// How a block's component is placed for the placed-copy tests (placed copies).
#[derive(Clone, Copy, Debug)]
enum CopyPlace {
    Translated,
    Rotated,
    Nested,
}

const COPY_PLACES: [CopyPlace; 3] = [CopyPlace::Translated, CopyPlace::Rotated, CopyPlace::Nested];

/// A 20 x 20 x 10 block "Block" (local corner [3, 2, 0]) in a component placed as `place`, root
/// active, with `feature` its box feature's name.
fn copy_block(place: Option<CopyPlace>) -> Session {
    let mut s = Session::default();
    let make = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [3, 2, 0], "body_name": "Block"}));
    };
    match place {
        None => make(&mut s),
        Some(CopyPlace::Translated | CopyPlace::Rotated) => {
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            make(&mut s);
            let mut p = json!({"occurrence": part["occurrence"], "translate": [50, 7, 100]});
            if matches!(place, Some(CopyPlace::Rotated)) {
                p["axis"] = json!([1, 0, 0]);
                p["angle"] = json!("90 deg");
            }
            run(&mut s, "occurrence.move", p);
        }
        Some(CopyPlace::Nested) => {
            let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}));
            let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
            make(&mut s);
            run(&mut s, "occurrence.move", json!({"occurrence": inner["occurrence"], "translate": [5, 0, 30], "axis": [0, 1, 0], "angle": "90 deg"}));
            run(&mut s, "occurrence.move", json!({"occurrence": outer["occurrence"], "translate": [20, 10, 70]}));
        }
    }
    if place.is_some() {
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    s
}

/// The block's placement frame.
fn block_frame(s: &Session) -> solidcraft_doc::Mat {
    s.body_frames().iter().find(|(w, _, _)| w == "Block").map(|(.., m)| *m).unwrap_or(solidcraft_doc::IDENTITY)
}

fn to_world_point(s: &Session, p: [f64; 3]) -> Value {
    let q = solidcraft_doc::apply_point(&block_frame(s), Vec3::new(p[0], p[1], p[2]));
    json!([q.x, q.y, q.z])
}

fn to_world_dir(s: &Session, d: [f64; 3]) -> Value {
    let q = solidcraft_doc::apply_vector(&block_frame(s), Vec3::new(d[0], d[1], d[2]));
    json!([q.x, q.y, q.z])
}

/// The world boxes and volumes of every body but the original block, sorted.
fn copies_world(s: &Session) -> Vec<([f64; 6], f64)> {
    let world = s.world_state().unwrap();
    let mut out: Vec<([f64; 6], f64)> = world
        .bodies
        .iter()
        .filter(|b| b.name != "Block")
        .map(|b| {
            let bb = b.mesh().bounds();
            let r = |x: f64| (x * 1e4).round() / 1e4;
            ([r(bb.min.x), r(bb.min.y), r(bb.min.z), r(bb.max.x), r(bb.max.y), r(bb.max.z)], b.measure().map(|m| m.volume).unwrap_or(0.0))
        })
        .collect();
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The box of a local box carried by the placement `m` (exact for quarter turns).
fn placed_box(m: &solidcraft_doc::Mat, b: [f64; 6]) -> [f64; 6] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for i in 0..8 {
        let c = Vec3::new(b[3 * (i & 1)], b[1 + 3 * ((i >> 1) & 1)], b[2 + 3 * ((i >> 2) & 1)]);
        let q = solidcraft_doc::apply_point(m, c);
        for (k, v) in [q.x, q.y, q.z].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    let r = |x: f64| (x * 1e4).round() / 1e4;
    [r(lo[0]), r(lo[1]), r(lo[2]), r(hi[0]), r(hi[1]), r(hi[2])]
}

/// Run `command` on the block placed as `place`, with `params(world_point, world_dir)` giving the
/// world form of local parameters, and on the unplaced block with the local ones: each copy in the
/// placed design is the unplaced copy carried by the placement, with its volume.
fn check_placed_copies(what: &str, command: &str, local: impl Fn(&dyn Fn([f64; 3]) -> Value, &dyn Fn([f64; 3]) -> Value) -> Value) {
    let mut flat = copy_block(None);
    let ident = |p: [f64; 3]| json!(p);
    let local_params = local(&ident, &ident);
    run(&mut flat, command, local_params);
    // The unplaced copies are the bodies that are not the original (in the block's own frame).
    let want: Vec<([f64; 6], f64)> = copies_world(&flat);
    assert!(!want.is_empty(), "{what}: the unplaced {command} made no copy");
    for place in COPY_PLACES {
        let mut s = copy_block(Some(place));
        let frame = block_frame(&s);
        let point = |p: [f64; 3]| to_world_point(&s, p);
        let dir = |d: [f64; 3]| to_world_dir(&s, d);
        let params = local(&point, &dir);
        match s.execute(command, &params) {
            Ok(_) => {}
            Err(e) => panic!("{what} {place:?}: {command} {params}: {e}"),
        }
        let mut expected: Vec<([f64; 6], f64)> = want.iter().map(|(b, v)| (placed_box(&frame, *b), *v)).collect();
        expected.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let got = copies_world(&s);
        assert_eq!(got.len(), expected.len(), "{what} {place:?}: copies {got:?}, want {expected:?}");
        for (g, e) in got.iter().zip(&expected) {
            let same = g.0.iter().zip(&e.0).all(|(a, b)| (a - b).abs() < 1e-3) && (g.1 - e.1).abs() < 1e-3;
            assert!(same, "{what} {place:?}: copy {g:?}, want {e:?}");
        }
    }
}

fn with_source(mut p: Value, bodies: bool) -> Value {
    if bodies {
        p["bodies"] = json!(["Block"]);
    } else {
        p["features"] = json!(["Box1"]);
    }
    p
}

/// a mirror of a placed body, picked as its feature or as the body, with its plane origin
/// and normal in the world.
#[test]
fn placed_mirror_copies_land_where_the_unplaced_copy_does() {
    for bodies in [true, false] {
        for (form, local_plane) in [("origin and normal", 0), ("x_dir and y_dir", 1)] {
            check_placed_copies(&format!("mirror {form} bodies={bodies}"), "solid.mirror", |pt, dr| {
                let plane = if local_plane == 0 {
                    json!({"origin": pt([13.0, 12.0, -30.0]), "normal": dr([0.0, 0.0, 1.0])})
                } else {
                    json!({"origin": pt([13.0, 12.0, -30.0]), "x_dir": dr([1.0, 0.0, 0.0]), "y_dir": dr([0.0, 1.0, 0.0])})
                };
                with_source(json!({"plane": plane, "name": "M"}), bodies)
            });
        }
    }
}

/// a circular pattern of a placed body, about an axis given in the world.
#[test]
fn placed_circular_pattern_copies_land_where_the_unplaced_copy_does() {
    for bodies in [true, false] {
        check_placed_copies(&format!("circular bodies={bodies}"), "solid.pattern.circular", |pt, dr| {
            with_source(
                json!({"axis": {"origin": pt([13.0, 40.0, -30.0]), "dir": dr([0.0, 0.0, 1.0])}, "count": 3, "angle": "360 deg", "name": "P"}),
                bodies,
            )
        });
    }
}

/// Linear and rectangular patterns of a placed body: directions given in the world.
#[test]
fn placed_rectangular_pattern_copies_land_where_the_unplaced_copy_does() {
    for bodies in [true, false] {
        check_placed_copies(&format!("rectangular bodies={bodies}"), "solid.pattern.rectangular", |_, dr| {
            with_source(
                json!({"dir1": dr([1.0, 0.0, 0.0]), "count1": 3, "spacing1": 30, "dir2": dr([0.0, 1.0, 0.0]), "count2": 2, "spacing2": 40, "name": "P"}),
                bodies,
            )
        });
    }
}

/// a mirror plane given by name on a placed part: a construction plane of the root, or one
/// made inside the part, lands the copy where the unplaced mirror does.
#[test]
fn placed_mirror_by_plane_name_lands_where_the_unplaced_copy_does() {
    for in_part in [false, true] {
        let mut flat = copy_block(None);
        run(&mut flat, "construct.plane.offset", json!({"base": {"origin": [13, 12, -30], "normal": [0, 0, 1]}, "offset": 0, "name": "Lim"}));
        run(&mut flat, "solid.mirror", json!({"features": ["Box1"], "plane": "Lim", "name": "M"}));
        let want = copies_world(&flat);
        for place in COPY_PLACES {
            let mut s = copy_block(Some(place));
            let frame = block_frame(&s);
            let base = json!({"origin": to_world_point(&s, [13.0, 12.0, -30.0]), "normal": to_world_dir(&s, [0.0, 0.0, 1.0])});
            if in_part {
                let comp = if matches!(place, CopyPlace::Nested) { "Inner" } else { "Part" };
                run(&mut s, "component.activate", json!({"component": comp}));
                // Commands speak the world: the plane is made where the placed part shows it.
                run(&mut s, "construct.plane.offset", json!({"base": base, "offset": 0, "name": "Lim"}));
                run(&mut s, "component.activate", json!({"component": "root"}));
            } else {
                run(&mut s, "construct.plane.offset", json!({"base": base, "offset": 0, "name": "Lim"}));
            }
            run(&mut s, "solid.mirror", json!({"features": ["Box1"], "plane": "Lim", "name": "M"}));
            let mut expected: Vec<([f64; 6], f64)> = want.iter().map(|(b, v)| (placed_box(&frame, *b), *v)).collect();
            expected.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let got = copies_world(&s);
            assert_eq!(got.len(), expected.len(), "in_part={in_part} {place:?}: {got:?} want {expected:?}");
            for (g, e) in got.iter().zip(&expected) {
                let same = g.0.iter().zip(&e.0).all(|(a, b)| (a - b).abs() < 1e-3) && (g.1 - e.1).abs() < 1e-3;
                assert!(same, "in_part={in_part} {place:?}: copy {g:?}, want {e:?}");
            }
        }
    }
}

/// Parting Draft with no `body` drafts the only body, so a parting plane given in world
/// coordinates goes into that body's frame: a block in a component placed 100 up, parted at
/// its middle in world terms, drafts as the unplaced block parted at its middle does.
#[test]
fn placed_parting_draft_without_a_body_maps_its_plane_into_the_blocks_frame() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"summary": true}))["total"]["volume_mm3"].as_f64().unwrap();
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut flat, "solid.parting_draft", json!({"plane": {"origin": [10, 10, 5], "normal": [0, 0, 1]}, "angle": 3}));
    let mut placed = Session::default();
    let part = run(&mut placed, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut placed, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut placed, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 100]}));
    run(&mut placed, "component.activate", json!({"component": "root"}));
    run(&mut placed, "solid.parting_draft", json!({"plane": {"origin": [10, 10, 105], "normal": [0, 0, 1]}, "angle": 3}));
    let (a, b) = (volume(&mut flat), volume(&mut placed));
    assert!((a - b).abs() < 1e-6 * a, "{a} vs {b}");
}

/// Parting Draft's Keep undrafted faces given in world coordinates are found in the placed
/// body's frame: the block placed 100 up, parted at its middle with its +X wall kept, drafts as
/// the unplaced block with the same wall kept, and differently from it with nothing kept.
#[test]
fn placed_parting_draft_keeps_the_wall_picked_in_world_coordinates() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"summary": true}))["total"]["volume_mm3"].as_f64().unwrap();
    let flat = |exclude: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        run(&mut s, "solid.parting_draft", json!({"plane": {"origin": [10, 10, 5], "normal": [0, 0, 1]}, "angle": 3, "exclude": exclude}));
        s
    };
    let mut kept = flat(json!([[20, 10, 5]]));
    let mut all = flat(json!([]));
    let mut placed = Session::default();
    let part = run(&mut placed, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut placed, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut placed, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 100]}));
    run(&mut placed, "component.activate", json!({"component": "root"}));
    run(&mut placed, "solid.parting_draft", json!({"plane": {"origin": [10, 10, 105], "normal": [0, 0, 1]}, "angle": 3, "exclude": [[20, 10, 105]]}));
    let (a, b, c) = (volume(&mut kept), volume(&mut placed), volume(&mut all));
    assert!((a - b).abs() < 1e-6 * a, "kept {a} vs placed {b}");
    assert!((a - c).abs() > 1e-3, "keeping the wall changes the draft: {a} vs {c}");
}

/// a draft's neutral plane with its origin in the air, on a block placed three ways, drafts
/// as the unplaced block does with the same local values.
#[test]
fn placed_draft_neutral_plane_in_the_air_maps_into_the_blocks_frame() {
    fn block(place: usize) -> Session {
        let mut s = Session::default();
        let make = |s: &mut Session| {
            run(s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        };
        match place {
            0 | 1 => {
                let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
                make(&mut s);
                let mut p = json!({"occurrence": part["occurrence"], "translate": [50, 0, 100]});
                if place == 1 {
                    p["axis"] = json!([1, 0, 0]);
                    p["angle"] = json!("90 deg");
                }
                run(&mut s, "occurrence.move", p);
            }
            _ => {
                let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}));
                let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
                make(&mut s);
                run(
                    &mut s,
                    "occurrence.move",
                    json!({"occurrence": inner["occurrence"], "translate": [5, 0, 30], "axis": [0, 1, 0], "angle": "90 deg"}),
                );
                run(&mut s, "occurrence.move", json!({"occurrence": outer["occurrence"], "translate": [20, 10, 70]}));
            }
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        s
    }
    let world = |s: &Session, local: [f64; 3]| {
        let frames = s.body_frames();
        let (_, _, m) = frames.iter().find(|(w, _, _)| w == "Block").expect("Block is placed");
        let p = solidcraft_doc::apply_point(m, Vec3::new(local[0], local[1], local[2]));
        json!([p.x, p.y, p.z])
    };
    let world_dir = |s: &Session, local: [f64; 3]| {
        let frames = s.body_frames();
        let (_, _, m) = frames.iter().find(|(w, _, _)| w == "Block").expect("Block is placed");
        let d = solidcraft_doc::apply_vector(m, Vec3::new(local[0], local[1], local[2]));
        json!([d.x, d.y, d.z])
    };
    for neutral_z in [-30.0, 5.0] {
        let mut flat = Session::default();
        run(&mut flat, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        run(
            &mut flat,
            "solid.draft",
            json!({"faces": [[10, 20, 5]], "neutral": {"origin": [10, 10, neutral_z], "normal": [0, 0, 1]}, "pull": [0, 0, 1], "angle": "5 deg", "body": "Block"}),
        );
        let want = volume(&mut flat);
        for place in 0..3 {
            let mut s = block(place);
            let faces = json!([world(&s, [10.0, 20.0, 5.0])]);
            let neutral = json!({"origin": world(&s, [10.0, 10.0, neutral_z]), "normal": world_dir(&s, [0.0, 0.0, 1.0])});
            let pull = world_dir(&s, [0.0, 0.0, 1.0]);
            run(&mut s, "solid.draft", json!({"faces": faces, "neutral": neutral, "pull": pull, "angle": "5 deg", "body": "Block"}));
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-6, "place {place}, neutral z {neutral_z}: volume {got}, unplaced {want}");
        }
    }
}

/// Vertex chamfer picks spanning multiple placed bodies without `body` are refused explicitly
/// rather than silently cutting only the first body, while picks on one moved body target it.
#[test]
fn vertex_chamfer_refuses_multi_body_picks_and_targets_moved_body() {
    let mut s = two_parts(0.0, [0.0, 0.0, 50.0]);
    let err = refused(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 0], [40, 30, 60]], "distance": 1}));
    assert!(err.contains("the picks lie on 2 bodies, Base block and Cap block"), "{err}");
    assert_eq!((body_volume(&s, "Base block"), body_volume(&s, "Cap block")), (BLOCK, BLOCK));

    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 50]], "distance": 3}));
    assert_eq!(body_volume(&s, "Base block"), BLOCK);
    assert!((body_volume(&s, "Cap block") - (BLOCK - 4.5)).abs() < 1e-6, "{}", body_volume(&s, "Cap block"));
}

/// Component Part holds "Block", 30 x 20 x 10 with a pocket 10 x 8 x 4 deep from (10, 6) in its
/// top, moved by (37, -12, 5) and then turned 30 deg about (1, 2, 3); the root is active when
/// `root`. With the frame Part shows in, to give picks in the world as the viewport does.
fn pocketed_turned_part(root: bool) -> (Session, solidcraft_doc::Mat) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 8, "height": 4, "corner": [10, 6, 6], "operation": "cut"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5]}));
    let frame = s.active_component_frame();
    if root {
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    (s, frame)
}

/// Where the part's point (x, y, z) shows in the world, as a pick.
fn shown(frame: &solidcraft_doc::Mat, x: f64, y: f64, z: f64) -> Value {
    let p = solidcraft_doc::apply_point(frame, Vec3::new(x, y, z));
    json!([p.x, p.y, p.z])
}

/// A dogbone on a part moved and turned in the assembly: its edge picks, its face picks and the
/// bit's axis are read in the part's frame, with the part or the root active. A 2 mm bit's relief
/// at a square corner takes (pi/2 - 1) mm2 of section along the pocket's 4 mm depth.
#[test]
fn dogbone_picks_map_into_a_moved_and_turned_part() {
    let relief = (std::f64::consts::FRAC_PI_2 - 1.0) * 4.0;
    for root in [false, true] {
        let (mut s, frame) = pocketed_turned_part(root);
        let v0 = body_volume(&s, "Block");
        run(&mut s, "solid.dogbone", json!({"edges": [shown(&frame, 10.0, 6.0, 8.0)], "diameter": 2}));
        let one = v0 - body_volume(&s, "Block");
        assert!((one - relief).abs() < 1e-6 * v0, "root active {root}: one corner took {one}, want {relief}");
        // The pocket's floor: all four corners, the bit along the part's Z.
        let (mut s, frame) = pocketed_turned_part(root);
        let z = solidcraft_doc::apply_vector(&frame, Vec3::new(0.0, 0.0, 1.0));
        run(&mut s, "solid.dogbone", json!({"faces": [shown(&frame, 15.0, 10.0, 6.0)], "diameter": 2, "along": [z.x, z.y, z.z]}));
        let four = v0 - body_volume(&s, "Block");
        assert!((four - 4.0 * relief).abs() < 1e-6 * v0, "root active {root}: the floor's corners took {four}, want {}", 4.0 * relief);
    }
}

/// A midsurface of a plate in a part moved and turned in the assembly, with the part active (the
/// moves captured or not): the pair of faces it finds itself, or the pair picked where the plate
/// is shown, gives the one sheet half way through the 40 x 30 x 2 plate, as the plate left where
/// it was does. The faces the command found were taken into the part's frame a second time, and
/// the picked ones not at all, so both were refused ("no face of the body at").
#[test]
fn a_midsurface_of_a_moved_and_turned_part_finds_its_faces() {
    let plate = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"}));
    };
    for captured in [true, false] {
        for picked in [false, true] {
            let (mut s, frame) = turned_part(plate, true, (Active::Part, captured));
            let mut p = json!({"body": "Plate", "max_thickness": "5 mm"});
            if picked {
                p["pairs"] = json!([[shown(&frame, 20.0, 15.0, 2.0), shown(&frame, 20.0, 15.0, 0.0)]]);
            }
            run(&mut s, "surface.midsurface", p);
            let made: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n != "Plate").collect();
            let [sheet] = made.as_slice() else { panic!("captured {captured}, picked {picked}: {made:?}") };
            let (lo, hi) = own_bounds(&s, sheet);
            assert!(
                near(lo, Vec3::new(0.0, 0.0, 1.0)) && near(hi, Vec3::new(40.0, 30.0, 1.0)),
                "captured {captured}, picked {picked}: {lo:?} {hi:?}"
            );
        }
    }
}

/// A nut's mounting hole on a sheet in a part moved and turned, with the part or the root active,
/// with and without `direction`: it cuts what the same hole cuts in the part left where it was.
#[test]
fn press_in_hardware_on_a_moved_and_turned_sheet() {
    let plate = |turned: bool, root: bool| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
        run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 2]}));
        if turned {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5]}));
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5]}));
        }
        let frame = s.active_component_frame();
        if root {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        (s, frame)
    };
    let (mut s, _) = plate(false, false);
    let v0 = body_volume(&s, "Plate");
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, 2]}));
    let hole = v0 - body_volume(&s, "Plate");
    assert!(hole > 1.0, "{hole}");
    for root in [false, true] {
        for with_direction in [false, true] {
            let (mut s, frame) = plate(true, root);
            let mut p = json!({"kind": "nut", "thread": "M3", "position": shown(&frame, 50.0, 30.0, 2.0)});
            if with_direction {
                let down = solidcraft_doc::apply_vector(&frame, Vec3::new(0.0, 0.0, -1.0));
                p["direction"] = json!([down.x, down.y, down.z]);
            }
            run(&mut s, "sheet.hardware", p);
            let cut = v0 - body_volume(&s, "Plate");
            assert!((cut - hole).abs() < 1e-6 * v0, "root active {root}, direction {with_direction}: cut {cut}, want {hole}");
        }
    }
}

/// Which component is active as a command runs on the turned part.
#[derive(Clone, Copy, Debug)]
enum Active {
    Part,
    Root,
    /// Component Other, moved and turned otherwise.
    Other,
}

/// How [`turned_part`] places Part.
const PLACINGS: [(Active, bool); 6] =
    [(Active::Part, true), (Active::Root, true), (Active::Other, true), (Active::Part, false), (Active::Root, false), (Active::Other, false)];

/// Component Part, built by `build`, moved by (37, -12, 5) and then turned 30 deg about (1, 2, 3)
/// when `turned`, the moves captured or left pending (`captured`); `active` is then made active.
/// With the frame Part shows in.
fn turned_part(build: impl Fn(&mut Session), turned: bool, (active, captured): (Active, bool)) -> (Session, solidcraft_doc::Mat) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    build(&mut s);
    if turned {
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5], "capture": captured}));
        let turn = json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5], "capture": captured});
        run(&mut s, "occurrence.move", turn);
    }
    let frame = s.active_component_frame();
    match active {
        Active::Part => {}
        Active::Root => {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        Active::Other => {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [-20, 30, 7], "axis": [0, 0, 1], "angle": "45 deg"}));
            run(&mut s, "component.activate", json!({"component": "Other"}));
        }
    }
    (s, frame)
}

/// A body's bounds in its own component's frame, wherever the component is placed.
fn own_bounds(s: &Session, body: &str) -> (Vec3, Vec3) {
    let b = s.model.state().body(body).unwrap_or_else(|| panic!("no body {body}")).mesh().bounds();
    (b.min, b.max)
}

/// Split Face on a part moved and turned, with the part, the root or another component active,
/// the moves captured or not (#30845): the face picked, and the plane or the tool face given,
/// where the part is shown. A 20 x 10 x 10 block's 20 x 10 top split at its middle (x = 10, by the
/// plane or by the extended side of a 5 mm cube beside it) makes 7 faces, four of them 10 x 10.
#[test]
fn split_face_picks_map_into_a_moved_and_turned_part() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
        run(s, "solid.box", json!({"corner": [10, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    };
    for placing in PLACINGS {
        for by_tool in [false, true] {
            let (mut s, frame) = turned_part(build, true, placing);
            let mut p = json!({"faces": [shown(&frame, 5.0, 5.0, 10.0)], "body": "Block"});
            if by_tool {
                p["tool"] = json!({"body": "Cutter", "point": shown(&frame, 10.0, 14.0, 2.0)});
            } else {
                let x = solidcraft_doc::apply_vector(&frame, Vec3::X);
                p["plane"] = json!({"origin": shown(&frame, 10.0, 0.0, 0.0), "normal": [x.x, x.y, x.z]});
            }
            run(&mut s, "solid.split_face", p);
            let faces = run(&mut s, "model.faces", json!({"body": "Block"}));
            let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
            let squares = areas.iter().filter(|a| (*a - 100.0).abs() < 1e-6).count();
            assert!(areas.len() == 7 && squares == 4, "{placing:?}, by tool {by_tool}: {areas:?}");
        }
    }
}

/// A shared cut crosses each picked face where the body is placed. The root block spans
/// x = 0..20 and the moved block x = 5..25. At x = 10 the tops become 100 + 100 and 50 + 150.
#[test]
fn split_face_uses_the_same_shown_tool_for_bodies_in_different_frames() {
    for tool_face in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":10,"height":10,"body_name":"RootBlock"}));
        run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
        run(&mut s, "solid.box", json!({"corner":[0,12,0],"length":20,"width":10,"height":10,"body_name":"MovedBlock"}));
        run(&mut s, "component.activate", json!({"component":"root"}));
        run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[5,0,0]}));
        run(&mut s, "solid.box", json!({"corner":[5,24,0],"length":5,"width":5,"height":5,"body_name":"Cutter","name":"CutterBlock"}));

        let mut params = json!({"faces":[[9,15,10],[4,5,10]],"face_bodies":["MovedBlock","RootBlock"],"name":"Cut"});
        if tool_face {
            params["tool"] = json!({"body":"Cutter","point":[10,25,2]});
        } else {
            params["plane"] = json!({"origin":[10,0,0],"normal":[1,0,0]});
        }
        run(&mut s, "solid.split_face", params);
        let root = face_areas(&mut s, "RootBlock");
        let moved = face_areas(&mut s, "MovedBlock");
        assert_eq!(root.len(), 7, "{root:?}");
        assert_eq!(moved.len(), 7, "{moved:?}");
        assert_eq!(root.iter().filter(|area| (**area - 100.0).abs() < 1e-6).count(), 4, "{root:?}");
        assert!(moved.iter().any(|area| (*area - 50.0).abs() < 1e-6), "{moved:?}");
        assert!(moved.iter().any(|area| (*area - 150.0).abs() < 1e-6), "{moved:?}");
        assert!(has_edge_at(&mut s, "RootBlock", Vec3::new(10.0, 5.0, 10.0)));
        assert!(has_edge_at(&mut s, "MovedBlock", Vec3::new(10.0, 17.0, 10.0)));
        if tool_face {
            let cut = s.doc.find_feature("Cut").unwrap();
            assert_eq!(cut.face_names.len(), 3, "the cutter follows both target picks");
            assert!(!cut.face_names[2].is_empty(), "the cutter face keeps its name");
            run(&mut s, "timeline.edit", json!({"feature":"CutterBlock","set":{"length":"7 mm"}}));
            for (body, y) in [("RootBlock", 5.0), ("MovedBlock", 17.0)] {
                assert_eq!(face_areas(&mut s, body).len(), 7);
                assert!(has_edge_at(&mut s, body, Vec3::new(12.0, y, 10.0)));
            }
        }
    }
}

#[test]
fn multi_body_split_face_refuses_a_later_target_or_cutter_occurrence() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Repeated"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "occurrence.copy", json!({"component":"Part","translate":[20,0,0]}));
    for (name, y) in [("A", 15), ("B", 30)] {
        run(&mut s, "solid.box", json!({"corner":[20,y,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    let before = s.doc.features.len();
    let later = "Repeated (Part:2)";
    for params in [
        json!({"faces":[[24,5,10],[24,18,10]],"face_bodies":[later,"A"],"plane":{"origin":[25,0,0],"normal":[1,0,0]}}),
        json!({"faces":[[24,18,10],[24,34,10]],"face_bodies":["A","B"],"tool":{"body":later,"point":[20,5,5]}}),
    ] {
        let error = s.execute("solid.split_face", &params).unwrap_err().to_string();
        assert!(error.contains("select `Repeated` instead"), "{error}");
        assert_eq!(s.doc.features.len(), before);
        for body in ["Repeated", later, "A", "B"] {
            assert_eq!(face_areas(&mut s, body).len(), 6);
        }
        assert!(!has_edge_at(&mut s, later, Vec3::new(25.0, 5.0, 10.0)));
    }
}

#[test]
fn multi_body_split_face_uses_the_canonical_path_for_a_nested_component() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name":"Parent","grounded":false}))["component"].as_u64().unwrap();
    run(&mut s, "component.create", json!({"name":"Child","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Nested"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "occurrence.copy", json!({"component":parent,"translate":[20,0,0]}));
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "solid.box", json!({"corner":[x,15,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    let later = s.body_frames().iter().find(|(world, own, _)| own == "Nested" && world != own).unwrap().0.clone();
    let params = json!({"faces":[[24,5,10],[24,18,10]],"face_bodies":[later,"B"],"plane":{"origin":[25,0,0],"normal":[1,0,0]}});
    let error = s.execute("solid.split_face", &params).unwrap_err().to_string();
    assert!(error.contains("select `Nested` instead"), "{error}");
    assert_eq!(face_areas(&mut s, &later).len(), 6);
    assert!(!has_edge_at(&mut s, &later, Vec3::new(25.0, 5.0, 10.0)));

    run(&mut s, "solid.split_face", json!({"faces":[[4,5,10],[4,18,10]],"face_bodies":["Nested","A"],"plane":{"origin":[5,0,0],"normal":[1,0,0]}}));
    for (body, y) in [("Nested", 5.0), ("A", 20.0)] {
        assert_eq!(face_areas(&mut s, body).len(), 7);
        assert!(has_edge_at(&mut s, body, Vec3::new(5.0, y, 10.0)));
    }
}

#[test]
fn multi_body_split_face_refuses_the_whole_feature_if_it_misses_one_body() {
    let mut s = Session::default();
    for (name, x) in [("Crossed", 0), ("Missed", 20)] {
        run(&mut s, "solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name}));
    }
    let before = s.doc.features.len();
    let params = json!({"faces":[[4,5,10],[24,5,10]],"face_bodies":["Crossed","Missed"],"plane":{"origin":[5,0,0],"normal":[1,0,0]}});
    for bad_bodies in [json!([]), json!("Crossed")] {
        let mut bad = params.clone();
        bad["face_bodies"] = bad_bodies;
        let error = s.execute("solid.split_face", &bad).unwrap_err().to_string();
        assert!(error.contains("`face_bodies` must be a non-empty list"), "{error}");
    }
    let mut conflicting = params.clone();
    conflicting["faces"][0] = json!({"point":[4,5,10],"body":"Missed"});
    let error = s.execute("solid.split_face", &conflicting).unwrap_err().to_string();
    assert!(error.contains("a face pick's body must match its entry"), "{error}");
    let error = s.execute("solid.split_face", &params).unwrap_err().to_string();
    assert!(error.contains("the tool does not cross the selected faces"), "{error}");
    assert_eq!(s.doc.features.len(), before);
    assert_eq!(face_areas(&mut s, "Crossed").len(), 6);
    assert_eq!(face_areas(&mut s, "Missed").len(), 6);
    assert!(!has_edge_at(&mut s, "Crossed", Vec3::new(5.0, 5.0, 10.0)));
}

#[test]
fn multi_body_split_face_follows_a_foreign_construction_plane() {
    let mut s = Session::default();
    for (name, y) in [("A", 0), ("B", 15)] {
        run(&mut s, "solid.box", json!({"corner":[0,y,0],"length":20,"width":10,"height":10,"body_name":name}));
    }
    run(&mut s, "component.create", json!({"name":"PlanePart","grounded":false}));
    run(&mut s, "construct.plane.offset", json!({"base":"YZ","offset":5,"name":"CutPlane"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "solid.split_face", json!({"faces":[[4,5,10],[4,20,10]],"face_bodies":["A","B"],"plane":"CutPlane"}));
    for body in ["A", "B"] {
        let areas = face_areas(&mut s, body);
        assert!(areas.iter().any(|area| (*area - 50.0).abs() < 1e-6), "{areas:?}");
    }
    run(&mut s, "occurrence.move", json!({"occurrence":"PlanePart:1","translate":[2,0,0],"capture":true}));
    for body in ["A", "B"] {
        let areas = face_areas(&mut s, body);
        assert_eq!(areas.len(), 7, "{areas:?}");
        assert!(areas.iter().any(|area| (*area - 70.0).abs() < 1e-6), "{areas:?}");
        assert!(areas.iter().any(|area| (*area - 130.0).abs() < 1e-6), "{areas:?}");
    }
}

/// The areas of `body`'s faces.
fn face_areas(s: &mut Session, body: &str) -> Vec<f64> {
    let faces = run(s, "model.faces", json!({"body": body}));
    faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect()
}

fn has_edge_at(s: &mut Session, body: &str, midpoint: Vec3) -> bool {
    let edges = run(s, "model.edges", json!({"body": body}));
    edges["edges"].as_array().unwrap().iter().any(|edge| {
        let [x, y, z] = serde_json::from_value::<[f64; 3]>(edge["mid"].clone()).unwrap();
        near(Vec3::new(x, y, z), midpoint)
    })
}

/// Split Face with a tool face on a part placed apart from the faces it splits cuts where the
/// tool is shown, not where its part was made (#30986 refused it; a tool placed less than its pick
/// tolerance away was found where it was made and cut there, with no word). The 20 x 10 block is
/// in a part moved by `offset` along X, its cutter's x = 15 + offset face in the root, so the block's
/// top splits 15 mm along from its shown left end: into 150 and 50 mm2. Moved by 0.3 mm, under the
/// cutter's pick tolerance, the cut used to land 0.3 mm off, splitting the top into 153 and 47.
/// With the cutter in the moved part and the block in the root, the cut lands where it is shown too.
#[test]
fn split_face_cuts_where_a_tool_on_a_part_placed_apart_is_shown() {
    for offset in [0.3, 40.0] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [offset, 0, 0]}));
        run(&mut s, "solid.box", json!({"corner": [15.0 + offset, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
        let p = json!({"faces": [[5.0 + offset, 5, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [15.0 + offset, 14.5, 2.5]}});
        run(&mut s, "solid.split_face", p);
        let areas = face_areas(&mut s, "Block");
        let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
        assert!(areas.len() == 7 && has(150.0) && has(50.0), "moved {offset}: {areas:?}");
    }
    // The other way round: the block in the root, the cutter in a part moved 40 mm back along X.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Tools", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [55, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Tools:1", "translate": [-40, 0, 0]}));
    run(&mut s, "solid.split_face", json!({"faces": [[5, 5, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [15, 14.5, 2.5]}}));
    let areas = face_areas(&mut s, "Block");
    let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(150.0) && has(50.0), "{areas:?}");
    // A point on no face of the tool where it is shown is still refused.
    let error = s.execute("solid.split_face", &json!({"faces": [[2, 5, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [55, 14.5, 2.5]}}));
    assert!(error.unwrap_err().to_string().contains("no face of `Cutter` at the tool point"));
}

/// Split Face with its tool on a part nested two deep, the inner placement turned and the outer
/// one moved, so the order of the placements matters. `Sub` is moved 40 along X; `Inner`, inside
/// it, is turned 90 degrees about Z (local (x, y) shows at (-y, x)); the cutter is the box at
/// x 42..47, y 20..25 in `Inner`, so it shows at x 15..20, y 42..47. The 20 x 10 block is in
/// `Base`, moved 30 along Y, so it shows at x 0..20, y 30..40. The cutter's face at local
/// y = 25 shows at x = 15, so the block's top splits into 150 and 50 mm2.
///
/// Each wrong frame puts the cutter away from the tool point, so the split is refused and the
/// test fails. The block's frame is not the root's, so a swapped multiply
/// (`source * inverse(target)`: the block's -30 Y applied before the turn and the move) shows
/// the cutter at x 45..50, y 42..47 in the block's frame instead of x 15..20, y 12..17; the inner
/// placement alone at x -25..-20; the outer one alone at x 82..87; the cutter where it was made
/// at x 42..47, y 20..25.
#[test]
fn split_face_cuts_where_a_tool_nested_two_deep_and_turned_is_shown() {
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "parent": "root", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "parent": "root", "grounded": false}))["occurrence"].as_u64().unwrap();
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": "Sub", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [42, 20, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "translate": [40, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": base, "translate": [0, 30, 0]}));
    let (lo, hi) = world_bbox(&s, "Cutter");
    assert!(near(lo, Vec3::new(15.0, 42.0, 0.0)) && near(hi, Vec3::new(20.0, 47.0, 5.0)), "the cutter shows at {lo:?} {hi:?}");
    let (lo, hi) = world_bbox(&s, "Block");
    assert!(near(lo, Vec3::new(0.0, 30.0, 0.0)) && near(hi, Vec3::new(20.0, 40.0, 10.0)), "the block shows at {lo:?} {hi:?}");
    run(&mut s, "solid.split_face", json!({"faces": [[5, 35, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [15, 44.5, 2.5]}}));
    let areas = face_areas(&mut s, "Block");
    let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(150.0) && has(50.0), "{areas:?}");
}

/// The reverse: the faces' body on a part nested two deep, turned and moved, and the tool on a
/// part moved in the root. `Sub` is moved 40 along X and `Inner`, inside it, turned 90 degrees
/// about Z, so the 20 x 10 block made in `Inner` shows at x 30..40, y 0..20. The cutter, the box
/// at x 45..50, y 45..50 in `Tools`, moved -30 along Y, shows at y 15..20; its face at y = 15
/// splits the block's top across its length into 10 x 15 = 150 and 10 x 5 = 50 mm2.
///
/// In the block's frame the cutter belongs at x 15..20, y -10..-5 (moved back 40, turned back),
/// where the tool point (15, -7.5, 2.5) is on its face. A swapped multiply
/// (`source * inverse(target)`) puts it at y -40..-35, since the -30 Y move is then not turned
/// back; the inner placement alone at y -50..-45. Either way the split is refused and the test
/// fails.
#[test]
fn split_face_cuts_on_faces_nested_two_deep_and_turned_with_a_tool_in_the_root() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "parent": "root", "grounded": false}))["occurrence"].as_u64().unwrap();
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": "Sub", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
    let tools = run(&mut s, "component.create", json!({"name": "Tools", "parent": "root", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [45, 45, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "translate": [40, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": tools, "translate": [0, -30, 0]}));
    let (lo, hi) = world_bbox(&s, "Block");
    assert!(near(lo, Vec3::new(30.0, 0.0, 0.0)) && near(hi, Vec3::new(40.0, 20.0, 10.0)), "the block shows at {lo:?} {hi:?}");
    let (lo, hi) = world_bbox(&s, "Cutter");
    assert!(near(lo, Vec3::new(45.0, 15.0, 0.0)) && near(hi, Vec3::new(50.0, 20.0, 5.0)), "the cutter shows at {lo:?} {hi:?}");
    run(&mut s, "solid.split_face", json!({"faces": [[35, 5, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [47.5, 15, 2.5]}}));
    let areas = face_areas(&mut s, "Block");
    let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(150.0) && has(50.0), "{areas:?}");
}

/// Moving the tool's part after the split cuts again where the tool now shows: the result read
/// before the move must not be reused. The block is in the root and the cutter in `Tools`, moved
/// -40 along X, so its face at x = 15 splits the block's top into 150 and 50 mm2. Then `Tools` is
/// turned about the line through the tool point (15, 14.5, 2.5) along Y, which lies in the
/// cutter's face, so the point stays on it: by atan(2 / 7.5) about +Y (right hand, so up turns
/// toward +X) the face leans to cross the top (z = 10, 7.5 above the point) at x = 15 + 2 = 17,
/// splitting it into 170 and 30 mm2.
#[test]
fn split_face_cuts_again_when_the_tool_part_moves_later() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
    let tools = run(&mut s, "component.create", json!({"name": "Tools", "parent": "root", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [55, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": tools, "translate": [-40, 0, 0]}));
    run(&mut s, "solid.split_face", json!({"faces": [[5, 5, 10]], "body": "Block", "tool": {"body": "Cutter", "point": [15, 14.5, 2.5]}}));
    let areas = face_areas(&mut s, "Block");
    let has = |areas: &[f64], a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(&areas, 150.0) && has(&areas, 50.0), "{areas:?}");
    let lean = cad_geom::det::atan(2.0 / 7.5).to_degrees();
    run(&mut s, "occurrence.move", json!({"occurrence": tools, "axis": [0, 1, 0], "angle": format!("{lean} deg"), "origin": [15, 14.5, 2.5]}));
    let areas = face_areas(&mut s, "Block");
    assert!(areas.len() == 7 && has(&areas, 170.0) && has(&areas, 30.0), "the cut follows the tool: {areas:?}");
}

/// Split Face on a further placement of a part, its tool face on the same placement, both named
/// as that placement shows them (`Cutter (Part:2)`): the tool is found where it is shown and the
/// split cuts the part's 20 x 10 top 15 mm along, into 150 and 50 mm2, in every placement.
#[test]
fn split_face_on_a_further_placement_takes_its_tool_from_that_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [10, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 60, 0]}));
    let p = json!({"faces": [[5, 65, 10]], "body": "Block (Part:2)", "tool": {"body": "Cutter (Part:2)", "point": [15, 74.5, 2.5]}});
    run(&mut s, "solid.split_face", p);
    let faces = run(&mut s, "model.faces", json!({"body": "Block"}));
    let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
    let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(150.0) && has(50.0), "{areas:?}");
}

/// Split Face given its faces by name, no `body`, a tool face and also a plane (which it ignores
/// when there is a tool) on a part moved 60 mm: the plane does not set the frame the tool's point
/// is read in, and the root block's 20 x 10 top is split 15 mm along by its root cutter, into 150
/// and 50 mm2.
#[test]
fn split_face_tool_point_ignores_an_unused_plane() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [10, 12, 0], "length": 5, "width": 5, "height": 5, "body_name": "Cutter"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 60, 0]}));
    let faces = run(&mut s, "model.faces", json!({"body": "Plate"}));
    let top = faces["faces"].as_array().unwrap().iter().find(|f| (f["centroid"][2].as_f64().unwrap() - 10.0).abs() < 1e-9).unwrap()["name"].clone();
    let p = json!({"faces": [top], "plane": {"face": [5, 65, 10], "normal": [0, 0, 1]}, "tool": {"body": "Cutter", "point": [15, 14.5, 2.5]}});
    run(&mut s, "solid.split_face", p);
    let faces = run(&mut s, "model.faces", json!({"body": "Plate"}));
    let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
    let has = |a: f64| areas.iter().any(|x| (x - a).abs() < 1e-6);
    assert!(areas.len() == 7 && has(150.0) && has(50.0), "{areas:?}");
}

/// An isoparametric curve in a sketch of a part moved and turned in the assembly, with the part or
/// another component active, run along a direction given in the world as its face pick is: the
/// curve crosses the block's 30 x 20 top along the diagonal that direction is where the part is
/// shown, from (5, 0) to (25, 20), as on the part left where it was. The face was found where it
/// is shown, but the direction was read unturned, so the curve ran askew.
#[test]
fn an_isoparametric_curve_on_a_moved_and_turned_part_runs_along_the_direction_shown() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    };
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(block, true, placing);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
        let d = solidcraft_doc::apply_vector(&frame, Vec3::new(1.0, 1.0, 0.0));
        run(&mut s, "sketch.isoparametric_curve", json!({"face": shown(&frame, 15.0, 10.0, 10.0), "direction": [d.x, d.y, d.z]}));
        let sketch_frame = s.active_component_frame();
        run(&mut s, "sketch.finish", json!({}));
        let wires = run(&mut s, "sketch.inspect", json!({"sketch": "Mark"}))["wires"].clone();
        let to_part = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&frame).unwrap(), &sketch_frame);
        let mut ends: Vec<Vec3> = wires
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|w| [w["start"].clone(), w["end"].clone()])
            .map(|e| solidcraft_doc::apply_point(&to_part, Vec3::new(e[0].as_f64().unwrap(), e[1].as_f64().unwrap(), e[2].as_f64().unwrap())))
            .collect();
        ends.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(ends.len() == 2 && near(ends[0], Vec3::new(5.0, 0.0, 10.0)) && near(ends[1], Vec3::new(25.0, 20.0, 10.0)), "{placing:?}: {ends:?}");
    }
}

/// Construction geometry picked on a part moved and turned, with the part, the root or another
/// component active, the moves captured or left pending: each is built where the design has the
/// part, as it is in the part left where it was. A construction finds its references where the
/// design places the bodies, without the moves not captured yet, so a pick on a part whose move
/// is pending is taken there from where the part is shown. Before, with the root active the picks
/// were looked for where the part is shown and refused (`no face at`) or met another vertex, and
/// with another component active a Tangent Plane's point was read off the face.
#[test]
fn construction_picks_on_a_part_whose_move_is_pending_are_found_where_the_design_has_it() {
    use crate::view::{construction_axes, construction_planes, construction_points};
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(s, "solid.cylinder", json!({"diameter": 10, "height": 10, "base": [50, 10, 0], "operation": "new", "body_name": "Rod"}));
    };
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(build, true, placing);
        // Where the design has the part: where it is shown once its moves are captured, and
        // where it was made while they are pending.
        let design = if placing.1 { frame } else { solidcraft_doc::IDENTITY };
        let at = |x: f64, y: f64, z: f64| shown(&frame, x, y, z);
        let placed = |x: f64, y: f64, z: f64| solidcraft_doc::apply_point(&design, Vec3::new(x, y, z));
        let turned = |x: f64, y: f64, z: f64| solidcraft_doc::apply_vector(&design, Vec3::new(x, y, z));
        // The plane touching the rod's side where it faces +Y, and its vertical axis.
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": at(55.0, 10.0, 5.0)}, "at": at(50.0, 15.0, 5.0), "name": "Touch"}));
        run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": at(55.0, 10.0, 5.0)}, "name": "Spin"}));
        // The plane halfway between the block's ends, and the block's top corner.
        run(&mut s, "construct.plane.midplane", json!({"a": {"face": at(0.0, 10.0, 5.0)}, "b": {"face": at(30.0, 10.0, 5.0)}, "name": "Half"}));
        run(&mut s, "construct.point.vertex", json!({"point": {"vertex": at(30.0, 20.0, 10.0)}, "name": "Corner"}));
        // The middle of its top front edge, 30 long, as the window gives it: the edge picked 12 along.
        let middle = json!({"type": "snap", "of": {"type": "edge", "at": at(12.0, 0.0, 10.0)}, "kind": "middle", "at": at(15.0, 0.0, 10.0)});
        run(&mut s, "construct.point.vertex", json!({"point": middle, "name": "Middle"}));
        let plane = |name: &str| construction_planes(&s).into_iter().find(|(_, n, _)| n == name).map(|(.., p)| p).unwrap();
        let touch = plane("Touch");
        assert!(
            touch.normal().dot(turned(0.0, 1.0, 0.0)).abs() > 1.0 - 1e-9 && (placed(50.0, 15.0, 5.0) - touch.origin).dot(touch.normal()).abs() < 1e-6,
            "{placing:?}: {touch:?}"
        );
        let half = plane("Half");
        assert!(
            half.normal().dot(turned(1.0, 0.0, 0.0)).abs() > 1.0 - 1e-9 && (placed(15.0, 0.0, 0.0) - half.origin).dot(half.normal()).abs() < 1e-6,
            "{placing:?}: {half:?}"
        );
        let (_, _, o, d) = construction_axes(&s).into_iter().find(|(_, n, ..)| n == "Spin").unwrap();
        let off = placed(50.0, 10.0, 0.0) - o;
        assert!(d.dot(turned(0.0, 0.0, 1.0)).abs() > 1.0 - 1e-9 && (off - d * off.dot(d)).length() < 1e-6, "{placing:?}: {o:?} {d:?}");
        let point = |name: &str| construction_points(&s).into_iter().find(|(_, n, _)| n == name).map(|(.., p)| p).unwrap();
        assert!(near(point("Corner"), placed(30.0, 20.0, 10.0)), "{placing:?}: {:?}", point("Corner"));
        assert!(near(point("Middle"), placed(15.0, 0.0, 10.0)), "{placing:?}: {:?}", point("Middle"));
    }
}

/// Offset Curve in a sketch of a part moved and turned in the assembly, or of the root, with the
/// face and the edge picked where the part is shown: the curve runs 5 mm in from the block's
/// front top edge, across its 30 mm top, where the same picks put it on the part left where it
/// was. The picks were read in the part's own frame and refused ("the face no longer exists").
#[test]
fn offset_curve_picks_on_a_moved_and_turned_part_are_read_where_it_is_shown() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    };
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(block, true, placing);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
        let p = json!({"face": shown(&frame, 15.0, 10.0, 10.0), "from": {"edge": shown(&frame, 15.0, 0.0, 10.0)}, "distance": 5});
        run(&mut s, "surface.offset_curve", p);
        let sketch_frame = s.active_component_frame();
        run(&mut s, "sketch.finish", json!({}));
        let wires = run(&mut s, "sketch.inspect", json!({"sketch": "Mark"}))["wires"].clone();
        let to_part = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&frame).unwrap(), &sketch_frame);
        let mut ends: Vec<Vec3> = wires
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|w| [w["start"].clone(), w["end"].clone()])
            .map(|e| solidcraft_doc::apply_point(&to_part, Vec3::new(e[0].as_f64().unwrap(), e[1].as_f64().unwrap(), e[2].as_f64().unwrap())))
            .collect();
        ends.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(ends.len() == 2 && near(ends[0], Vec3::new(0.0, 5.0, 10.0)) && near(ends[1], Vec3::new(30.0, 5.0, 10.0)), "{placing:?}: {ends:?}");
    }
}

/// Offset Curve in a sketch of the root, on a part placed twice: Part:1 moved 100 along X, Part:2
/// where the part was made. The face and the edge picked on Part:2, named by its body (`Block
/// (Part:2)`), give the curve 5 mm in from that placement's front top edge, across its 30 mm top.
#[test]
fn offset_curve_on_a_named_further_placement_is_made_on_that_placement() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0], "capture": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let body = "Block (Part:2)";
    run(&mut s, "surface.offset_curve", json!({"face": [15, 10, 10], "body": body, "from": {"edge": [15, 0, 10], "body": body}, "distance": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let wires = run(&mut s, "sketch.inspect", json!({"sketch": "Mark"}))["wires"].clone();
    let mut ends: Vec<Vec3> = wires
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|w| [w["start"].clone(), w["end"].clone()])
        .map(|e| Vec3::new(e[0].as_f64().unwrap(), e[1].as_f64().unwrap(), e[2].as_f64().unwrap()))
        .collect();
    ends.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(ends.len() == 2 && near(ends[0], Vec3::new(0.0, 5.0, 10.0)) && near(ends[1], Vec3::new(30.0, 5.0, 10.0)), "{ends:?}");
}

/// Fold, Jog and Unfold on a sheet in a part moved and turned, with the part, the root or another
/// component active, the moves captured or not (#30845): the line and the fixed point picked where
/// the sheet is shown give the sheet the shape the same picks give it in the part left where it
/// was. A fold reads its line in its own component and takes it into its sheet's as the design
/// places them: left in the sheet's frame, a fold made with the root active after a captured move
/// was moved twice and missed the sheet. The fold and the jog keep the 30 mm right side still,
/// which they would not choose themselves; an unfold's fixed point picked off the sheet is refused.
#[test]
fn fold_jog_and_unfold_on_a_moved_and_turned_sheet() {
    let plate = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
        run(s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 2]}));
    };
    let unmoved = (Active::Part, true);
    for (cmd, extra) in [("sheet.fold", json!({"angle": "90 deg"})), ("sheet.jog", json!({"offset": 15}))] {
        let params = |frame: &solidcraft_doc::Mat| {
            let mut p = extra.clone();
            p["points"] = json!([shown(frame, 70.0, 0.0, 2.0), shown(frame, 70.0, 60.0, 2.0)]);
            p["fixed"] = shown(frame, 90.0, 30.0, 2.0);
            p
        };
        let (mut s, frame) = turned_part(plate, false, unmoved);
        run(&mut s, cmd, params(&frame));
        let want = own_bounds(&s, "Plate");
        assert!(want.1.z > 10.0 && want.0.x > 0.0, "{cmd} bent the left side up: {want:?}");
        for placing in PLACINGS {
            let (mut s, frame) = turned_part(plate, true, placing);
            run(&mut s, cmd, params(&frame));
            let got = own_bounds(&s, "Plate");
            assert!(near(got.0, want.0) && near(got.1, want.1), "{cmd}, {placing:?}: {got:?}, want {want:?}");
        }
    }
    // Unfolded about a point on its right panel, which stays where it is: the flat lies where the
    // plate was, its top at z = 2.
    let folded = |s: &mut Session| {
        plate(s);
        run(s, "sheet.fold", json!({"points": [[70, 0, 2], [70, 60, 2]], "fixed": [90, 30, 2], "angle": "90 deg"}));
    };
    let (mut s, _) = turned_part(folded, false, unmoved);
    run(&mut s, "sheet.unfold", json!({"fixed": [90, 30, 2]}));
    let want = own_bounds(&s, "Plate");
    assert!((want.1.z - 2.0).abs() < 1e-6, "{want:?}");
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(folded, true, placing);
        run(&mut s, "sheet.unfold", json!({"fixed": shown(&frame, 90.0, 30.0, 2.0)}));
        let got = own_bounds(&s, "Plate");
        assert!(near(got.0, want.0) && near(got.1, want.1), "unfold, {placing:?}: {got:?}, want {want:?}");
    }
}

/// An extrude in a moved component ends on a plane given as a plane object, where the view shows
/// it (#8527): the plane goes into the component's frame, as a picked point does.
#[test]
fn an_extrude_to_a_plane_object_ends_on_it_in_a_moved_component() {
    let mut s = moved_part();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10]}));
    // The top face is at world z 20; the plane is at world z 40.
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "to": {"plane": {"origin": [65, 10, 40], "normal": [0, 0, 1]}}, "operation": "new"}));
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let (min, max) = world_bbox(&s, &body);
    assert!((min.z - 20.0).abs() < 1e-6 && (max.z - 40.0).abs() < 1e-6, "{min:?} {max:?}");
}

/// Two components may each hold a plane of one name (#11258). A plane name mapped into the frame
/// of a command's body is the plane the command takes by that name, the active component's own,
/// not the first plane of that name in the timeline, which here sits in a moved part.
#[test]
fn a_plane_name_two_components_share_maps_the_active_components_own_plane() {
    let mut s = Session::default();
    let left = run(&mut s, "component.create", json!({"name": "Left", "grounded": false}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 3, "name": "Mid"}));
    run(&mut s, "occurrence.move", json!({"occurrence": left["occurrence"], "translate": [0, 0, 4]}));
    run(&mut s, "component.create", json!({"name": "Right", "parent": 0}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": "Mid"}));
    let world = s.world_state().unwrap();
    let mut tops: Vec<f64> = world.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| b.mesh().bounds().max.z).collect();
    tops.sort_by(f64::total_cmp);
    assert_eq!(tops.len(), 2, "{tops:?}");
    assert!((tops[0] - 5.0).abs() < 1e-6, "split on Right's Mid (z = 5), not Left's (z = 7): {tops:?}");
}

/// A revolve in a moved component turns to a plane through its axis given as a plane object
/// (#8527): read where the view shows it, the plane holds the axis.
#[test]
fn a_revolve_to_a_plane_object_turns_to_it_in_a_moved_component() {
    let mut s = moved_part();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    // The axis is the part's Z, at world x 50; the world plane x = 50 holds it, a quarter turn
    // from the profile either way.
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Ring", "axis": {"origin": [50, 0, 0], "dir": [0, 0, 1]}, "to": {"plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}, "operation": "new", "name": "Turn"}),
    );
    let state = s.model.state();
    let volume = solidcraft_doc::kernel::measure(&state.bodies.last().unwrap().body).unwrap().volume;
    let quarter = std::f64::consts::PI * (10.0 * 10.0 - 5.0 * 5.0) * 5.0 / 4.0;
    assert!((volume - quarter).abs() < 1e-3 * quarter, "{volume} against {quarter}");
}

/// A scale's origin written `{x, y, z}` is taken into a moved part as `[x, y, z]` is.
#[test]
fn scale_of_a_moved_part_takes_an_object_origin() {
    for origin in [json!([37, 0, 0]), json!({"x": 37, "y": 0, "z": 0})] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, 0, 0]}));
        run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "origin": origin.clone()}));
        let (lo, hi) = world_bbox(&s, "Block");
        assert!(near(lo, Vec3::new(37.0, 0.0, 0.0)) && near(hi, Vec3::new(97.0, 40.0, 20.0)), "{origin}: {lo:?} {hi:?}");
    }
}

/// #31152: bodies of one part placed twice inside a grounded assembly held by a rigid group move
/// together; the assembly stays grounded.
#[test]
fn moving_repeated_placements_held_by_a_rigid_group_in_a_grounded_assembly_works() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Asm"}));
    run(&mut s, "component.create", json!({"name": "Hand", "parent": "Asm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Body1"}));
    run(&mut s, "occurrence.copy", json!({"occurrence": "Hand:1", "translate": [50, 0, 0]}));
    run(&mut s, "joint.rigid_group", json!({"occurrences": ["Asm:1", "Hand:1", "Hand:2"]}));
    let before = world_bbox(&s, "Body1");
    run(&mut s, "solid.move", json!({"bodies": ["Body1", "Body1 (Asm:1/Hand:2)"], "translate": [0, 0, 80]}));
    let after = world_bbox(&s, "Body1");
    assert!(near(after.0, before.0 + Vec3::new(0.0, 0.0, 80.0)), "{after:?} from {before:?}");
    assert!(s.doc.occurrences.iter().any(|o| o.name.starts_with("Asm") && o.grounded), "Asm stays grounded");
}

/// Parting Draft's Split check for a body picked by its second placement's world name: mapped to
/// its definition's name with the plane, as the command maps it. Upper:2 (2 thick, shown from
/// z = -2 to 0) crosses the plane at z = -1 and only touches the one at its bottom.
#[test]
fn parting_draft_split_check_maps_a_second_placement_s_body_name() {
    let (s, _) = lower_and_uppers();
    let body = Some("Upper block (Upper:2)");
    let middle = json!({"origin": [20, 15, -1], "normal": [0, 0, 1]});
    let bottom = json!({"origin": [20, 15, -2], "normal": [0, 0, 1]});
    assert!(!s.parting_draft_flat_back_shown(&middle, body, None));
    assert!(s.parting_draft_flat_back_shown(&bottom, body, None));
}

/// Surface Trim on a part moved and turned, with the part, the root or another component active,
/// the moves captured or not: the points to keep and a cutting plane are read where the part is
/// shown. A 20 x 10 floor (XY, x -10…10) and a 10 x 20 wall (YZ, z -10…10) cut by each other keep
/// the floor's x 0…10 and the wall's z 0…10; the floor cut by the plane x = 2 keeps x 2…10. With the
/// root or another component active the keep points stayed in the world (or in the active
/// component's frame): the mutual trim kept the wall's lower half without a word, and the plane
/// was refused ("the tool does not cross the selected faces"). With the part active, a tool face
/// and curves (cut along the part's Z) trim as before.
#[test]
fn surface_trim_keeps_and_planes_map_into_a_moved_and_turned_part() {
    let sheets = |s: &mut Session| {
        for (plane, name, p0, p1) in [("XY", "Floor", [-10, 0], [10, 10]), ("YZ", "Wall", [0, -10], [10, 10])] {
            let sketch = format!("{name} sketch");
            run(s, "sketch.create", json!({"plane": plane, "name": sketch}));
            run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
            run(s, "sketch.finish", json!({}));
            run(s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
        }
        run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(s, "sketch.line", json!({"points": [[3, -1], [3, 11]], "ids": ["c"]}));
        run(s, "sketch.finish", json!({}));
    };
    let x_span = |s: &Session, body: &str| {
        let (lo, hi) = own_bounds(s, body);
        (lo.x, hi.x, lo.z, hi.z)
    };
    let close = |got: (f64, f64, f64, f64), want: (f64, f64, f64, f64)| {
        [(got.0, want.0), (got.1, want.1), (got.2, want.2), (got.3, want.3)].iter().all(|(a, b)| (a - b).abs() < 1e-6)
    };
    for placing in PLACINGS {
        let (mut s, f) = turned_part(sheets, true, placing);
        let mutual = json!({"body": "Floor", "keep": shown(&f, 5.0, 5.0, 0.0), "with": "Wall", "keep_with": [shown(&f, 0.0, 5.0, 5.0)]});
        run(&mut s, "surface.trim", mutual);
        let (floor, wall) = (x_span(&s, "Floor"), x_span(&s, "Wall"));
        assert!(close(floor, (0.0, 10.0, 0.0, 0.0)), "{placing:?}: floor {floor:?}");
        assert!(close(wall, (0.0, 0.0, 0.0, 10.0)), "{placing:?}: wall {wall:?}");

        let (mut s, f) = turned_part(sheets, true, placing);
        let n = solidcraft_doc::apply_vector(&f, Vec3::new(1.0, 0.0, 0.0));
        let plane =
            json!({"body": "Floor", "plane": {"origin": shown(&f, 2.0, 0.0, 0.0), "normal": [n.x, n.y, n.z]}, "keep": shown(&f, 5.0, 5.0, 0.0)});
        run(&mut s, "surface.trim", plane);
        let floor = x_span(&s, "Floor");
        assert!(close(floor, (2.0, 10.0, 0.0, 0.0)), "{placing:?}: floor cut by the plane {floor:?}");
    }
    for captured in [true, false] {
        let (mut s, f) = turned_part(sheets, true, (Active::Part, captured));
        run(
            &mut s,
            "surface.trim",
            json!({"body": "Floor", "tool": {"body": "Wall", "point": shown(&f, 0.0, 5.0, 5.0)}, "keep": shown(&f, 5.0, 5.0, 0.0)}),
        );
        let floor = x_span(&s, "Floor");
        assert!(close(floor, (0.0, 10.0, 0.0, 0.0)), "captured {captured}: floor cut by the wall's face {floor:?}");

        let (mut s, f) = turned_part(sheets, true, (Active::Part, captured));
        let z = solidcraft_doc::apply_vector(&f, Vec3::new(0.0, 0.0, 1.0));
        let curves = json!({"sketch": "Cut", "direction": [z.x, z.y, z.z]});
        run(&mut s, "surface.trim", json!({"body": "Floor", "curves": curves, "keep": shown(&f, 5.0, 5.0, 0.0)}));
        let floor = x_span(&s, "Floor");
        assert!(close(floor, (3.0, 10.0, 0.0, 0.0)), "captured {captured}: floor cut along the curves {floor:?}");
    }
}

/// Edit Feature, with the root active, of a trim by curves made in a part moved and turned: the window
/// gives the saved cut direction back as it is, in the part's frame, and it was turned a second
/// time. A direction changed in the edit is still given in the world.
#[test]
fn redefining_a_trim_by_curves_in_a_turned_part_keeps_its_direction() {
    let build = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Floor sketch"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [-10, 0], "p1": [10, 10]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "Floor sketch", "body_name": "Floor"}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(s, "sketch.line", json!({"points": [[3, -1], [3, 11]], "ids": ["c"]}));
        run(s, "sketch.finish", json!({}));
    };
    let saved = |s: &Session, id: u64| match s.doc.feature(id).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::SurfaceTrim { curves: Some(c), .. }) => c.direction.map(|d| d.0),
        _ => None,
    };
    let (mut s, f) = turned_part(build, true, (Active::Part, true));
    let z = solidcraft_doc::apply_vector(&f, Vec3::new(0.0, 0.0, 1.0));
    let curves = json!({"sketch": "Cut", "curves": ["c"], "direction": [z.x, z.y, z.z]});
    let made = run(&mut s, "surface.trim", json!({"body": "Floor", "curves": curves, "keep": shown(&f, 5.0, 5.0, 0.0)}));
    let id = made["feature"].as_u64().unwrap();
    let before = saved(&s, id).unwrap();
    assert!(near(before, Vec3::new(0.0, 0.0, 1.0)), "{before:?}");
    run(&mut s, "component.activate", json!({"component": "root"}));

    let kept = json!({"sketch": "Cut", "curves": ["c"], "direction": [before.x, before.y, before.z]});
    let params = json!({"body": "Floor", "curves": kept, "keep": shown(&f, 5.0, 5.0, 0.0)});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.trim", "params": params}));
    assert_eq!(saved(&s, id), Some(before));
    let (lo, hi) = own_bounds(&s, "Floor");
    assert!((lo.x - 3.0).abs() < 1e-6 && (hi.x - 10.0).abs() < 1e-6, "{lo:?} {hi:?}");

    let tilted = solidcraft_doc::apply_vector(&f, Vec3::new(1.0, 0.0, 1.0));
    let new = json!({"sketch": "Cut", "curves": ["c"], "direction": [tilted.x, tilted.y, tilted.z]});
    let params = json!({"body": "Floor", "curves": new, "keep": shown(&f, 5.0, 5.0, 0.0)});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "surface.trim", "params": params}));
    let after = saved(&s, id).unwrap();
    assert!(near(after, Vec3::new(1.0, 0.0, 1.0)), "{after:?}");
}

/// A mutual trim's points to keep on the other sheet go into the frame of the sheet trimmed, as
/// the first sheet's do, not into the other sheet's own.
#[test]
fn a_mutual_trims_other_keep_points_go_into_the_first_sheets_frame() {
    let sheet = |s: &mut Session, plane: &str, name: &str, p0: [i32; 2], p1: [i32; 2]| {
        let sketch = format!("{name} sketch");
        run(s, "sketch.create", json!({"plane": plane, "name": sketch}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
    };
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    sheet(&mut s, "XY", "Floor", [-10, 0], [10, 10]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Second", "grounded": false}));
    sheet(&mut s, "YZ", "Wall", [0, -10], [10, 10]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5], "capture": true}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Second:1", "translate": [37, -12, 7], "capture": true}));
    // The floor is shown moved by (37, -12, 5) and the wall 2 mm higher.
    let params = json!({"body": "Floor", "keep": [42, -7, 5], "with": "Wall", "keep_with": [[37, -7, 12]]});
    let made = run(&mut s, "surface.trim", params);
    let Some(solidcraft_doc::FeatureKind::SurfaceTrim { keep_with, .. }) = made["feature"].as_u64().and_then(|id| s.doc.feature(id)).map(|f| &f.kind)
    else {
        panic!("no trim")
    };
    let kept: Vec<Vec3> = keep_with.iter().map(|p| p.0).collect();
    assert!(kept.len() == 1 && near(kept[0], Vec3::new(0.0, 5.0, 7.0)), "{kept:?}");
}

/// A cut whose tool grows by 1 mm on one face picked on it, in a part moved and turned, with the
/// part, the root or another component active, the moves captured or not: the 10 x 10 tool through
/// the 30 x 20 x 10 block grows on its x = 20 face only, so the hole is 11 x 10 and the block keeps
/// 6000 - 1100 = 4900 mm3, as in the part left where it was. The combine finds the face on its tools
/// moved into its target's frame, and the pick stayed in the world (with the root active) or went
/// into the active component's frame, so it was refused ("no tool face at"). Edit Feature gives the
/// faces back where they are shown, and as saved.
#[test]
fn a_combine_offset_on_a_face_of_a_moved_and_turned_tool_grows_that_face() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [10, 5, -5], "body_name": "Tool"}));
    };
    let cut = |at: Value| json!({"target": "Block", "tools": ["Tool"], "operation": "cut", "offset": 1, "offset_faces": [at]});
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(build, true, placing);
        run(&mut s, "solid.combine", cut(shown(&frame, 20.0, 10.0, 12.0)));
        let v = body_volume(&s, "Block");
        assert!((v - 4900.0).abs() < 1e-6, "{placing:?}: {v}");
    }
    let (mut s, frame) = turned_part(build, true, (Active::Part, true));
    let made = run(&mut s, "solid.combine", cut(shown(&frame, 20.0, 10.0, 12.0)));
    // Picked again on the tool's y = 15 face: the hole is 10 x 11.
    let p = cut(shown(&frame, 15.0, 15.0, 12.0));
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.combine", "params": p}));
    let v = body_volume(&s, "Block");
    assert!((v - 4900.0).abs() < 1e-6, "picked again: {v}");
    let Some(solidcraft_doc::FeatureKind::Combine { offset_faces, .. }) = made["feature"].as_u64().and_then(|id| s.doc.feature(id)).map(|f| &f.kind)
    else {
        panic!("no combine")
    };
    let saved: Vec<Vec3> = offset_faces.iter().map(|f| f.0).collect();
    assert!(saved.iter().all(|&f| near(f, Vec3::new(15.0, 15.0, 12.0))), "{saved:?}");
    // Given back as saved (as `timeline.inspect` reports it), the face stays the one it is.
    let p = cut(json!([saved[0].x, saved[0].y, saved[0].z]));
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.combine", "params": p}));
    let v = body_volume(&s, "Block");
    assert!((v - 4900.0).abs() < 1e-6, "as saved: {v}");
}

/// A point `[x, y, z]` in every form a plane's or an axis' origin takes: the array, the object,
/// and each of the two written with length expressions.
fn point_forms(p: &Value) -> [Value; 4] {
    let c = |i: usize| format!("{} mm", p[i].as_f64().unwrap());
    [p.clone(), json!({"x": p[0], "y": p[1], "z": p[2]}), json!([c(0), c(1), c(2)]), json!({"x": c(0), "y": c(1), "z": c(2)})]
}

/// A revolve about an axis given as `{origin, dir}` in a part moved and turned in the assembly,
/// with the part, the root or another component active, the moves captured or left pending: the
/// axis is where the part is shown, so it holds the sketch. With the root or another component
/// active and the moves pending, it was read where the design has the part and refused: "the
/// revolve axis does not lie in the sketch plane".
#[test]
fn a_revolve_about_an_axis_object_finds_the_sketch_where_the_part_is_shown() {
    let build = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(s, "sketch.finish", json!({}));
    };
    let quarter = std::f64::consts::PI * (10.0 * 10.0 - 5.0 * 5.0) * 5.0 / 4.0;
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(build, true, placing);
        let z = solidcraft_doc::apply_vector(&frame, Vec3::Z);
        let axis = json!({"origin": shown(&frame, 0.0, 0.0, 0.0), "dir": [z.x, z.y, z.z]});
        for (n, form) in point_forms(&axis["origin"]).into_iter().enumerate() {
            let name = format!("Turn{n}");
            let axis = json!({"origin": form, "dir": axis["dir"]});
            // The sketch named, or left to the revolve: the last one.
            let mut p = json!({"axis": axis, "angle": "90 deg", "operation": "new", "body_name": name});
            if n % 2 == 0 {
                p["sketch"] = json!("Ring");
            }
            if let Err(e) = s.execute("solid.revolve", &p) {
                panic!("{placing:?}, {p}: {e}");
            }
            let got = body_volume(&s, &name);
            assert!((got - quarter).abs() < 1e-3 * quarter, "{placing:?}, {p}: the ring turned to {got}, want {quarter}");
        }
    }
}

/// An extrude up to a plane given as an object, or up to a point in the air, in a part moved and
/// turned in the assembly with the root or another component active and its moves pending: the
/// plane and the point are where the part is shown, so the extent is as it is in the part left
/// where it was. The plane stayed in the world while the sketch was read where the design has the
/// part, and a 10 x 10 foot reaching a plane 30 mm over its sketch came out 34.8 mm high.
#[test]
fn an_extrude_up_to_a_plane_or_a_point_in_the_air_measures_from_where_the_part_is_shown() {
    let build = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
        run(s, "sketch.finish", json!({}));
    };
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(build, true, placing);
        let up = solidcraft_doc::apply_vector(&frame, Vec3::Z);
        let over = shown(&frame, 0.0, 0.0, 30.0);
        let under = shown(&frame, 10.0, 10.0, -8.0);
        for (n, form) in point_forms(&over).into_iter().enumerate() {
            let name = format!("Rod{n}");
            let to = json!({"plane": {"origin": form, "normal": [up.x, up.y, up.z]}});
            // The sketch named, or left to the extrude: the last one.
            let mut p = json!({"to": to, "operation": "new", "body_name": name});
            if n % 2 == 0 {
                p["sketch"] = json!("Foot");
            }
            run(&mut s, "solid.extrude", p.clone());
            let got = body_volume(&s, &name);
            assert!((got - 3000.0).abs() < 1e-3, "{placing:?}, {p}: up to a plane the foot holds {got}, want 3000");
        }
        for (n, to2) in [under.clone(), json!({"x": under[0], "y": under[1], "z": under[2]})].into_iter().enumerate() {
            let name = format!("Point{n}");
            let mut p = json!({"distance": 10, "to2": to2, "operation": "new", "body_name": name});
            if n % 2 == 0 {
                p["sketch"] = json!("Foot");
            }
            run(&mut s, "solid.extrude", p.clone());
            let got = body_volume(&s, &name);
            assert!((got - 1800.0).abs() < 1e-3, "{placing:?}, {p}: up to a point in the air the foot holds {got}, want 1800");
        }
    }
}

/// Align to a plane given as a plane object, or from one, on a part moved and turned in the
/// assembly, with the part, the root or another component active, the moves captured or left
/// pending: the plane is read where the part is shown, as the picked faces are. The plane stayed
/// in the world while the bodies were found in the part's frame, so the peg turned and landed off
/// the plane. A 5 mm peg at x 50 sits flat on the block's 20 mm top at (50, 0, 20)..(55, 5, 25).
#[test]
fn align_to_a_plane_object_lands_on_it_in_a_moved_and_turned_part() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(s, "solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Peg"}));
    };
    for placing in PLACINGS {
        for from_plane in [false, true] {
            let (mut s, frame) = turned_part(build, true, placing);
            let up = solidcraft_doc::apply_vector(&frame, Vec3::Z);
            let p = if from_plane {
                // The peg's bottom, as a plane facing down, onto the block's top face.
                json!({"bodies": ["Peg"], "from_plane": {"origin": shown(&frame, 50.0, 0.0, 0.0), "normal": [-up.x, -up.y, -up.z]}, "to_face": shown(&frame, 20.0, 15.0, 20.0)})
            } else {
                json!({"bodies": ["Peg"], "from_face": shown(&frame, 52.0, 2.0, 0.0), "to_plane": {"origin": shown(&frame, 0.0, 0.0, 20.0), "normal": [up.x, up.y, up.z]}})
            };
            run(&mut s, "solid.align", p);
            let (lo, hi) = own_bounds(&s, "Peg");
            assert!(
                near(lo, Vec3::new(50.0, 0.0, 20.0)) && near(hi, Vec3::new(55.0, 5.0, 25.0)),
                "{placing:?}, from a plane {from_plane}: the peg lies at {lo:?} {hi:?}"
            );
        }
    }
}

/// The height of the 10 x 10 foot of the sketch `Foot` extruded up to `to`, a point of the shown
/// model in the air.
fn foot_height(s: &mut Session, to: Value) -> f64 {
    run(s, "solid.extrude", json!({"sketch": "Foot", "to": to, "operation": "new", "body_name": "Rod"}));
    body_volume(s, "Rod") / 100.0
}

fn foot_part() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// A part placed twice, the first placement moved and not captured, the second one active: the
/// sketch is the active component's, so the target is read in the active placement, and the move
/// of the other one changes nothing.
#[test]
fn an_extrude_to_a_point_in_the_air_ignores_the_pending_move_of_another_placement() {
    let mut s = foot_part();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10], "capture": false}));
    run(&mut s, "component.activate", json!({"component": "Part", "occurrence": second, "path": [second]}));
    let frame = s.active_component_frame();
    let got = foot_height(&mut s, shown(&frame, 10.0, 10.0, 30.0));
    assert!((got - 30.0).abs() < 1e-6, "the foot is {got} high, want 30");
}

/// Only the active component has a move not captured, and the sketch is in another one left where
/// it is: the foot is built where the sketch is shown, so it reaches the height of the target.
#[test]
fn an_extrude_to_a_point_in_the_air_with_only_the_active_component_moved() {
    let mut s = foot_part();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [0, 0, 100], "capture": false}));
    run(&mut s, "component.activate", json!({"component": "Other"}));
    let got = foot_height(&mut s, json!([10, 10, 30]));
    assert!((got - 30.0).abs() < 1e-6, "the foot is {got} high, want 30");
}

/// Two parts placed apart whose bodies have a face at the same point in their own frames: A (25 x
/// 50 x 10) placed at x = 200, B (40 x 30 x 10) at x = 10. B doubled about the middle of its top,
/// picked where it is shown (30, 15, 10), is doubled about that point of B, (20, 15, 10) in its own
/// frame, which is on A's top in A's frame too: the pick is named on B, the body under it.
#[test]
fn scale_about_a_face_is_about_the_picked_body_not_another_with_a_face_there() {
    let mut s = Session::default();
    for (name, size, at) in [("A", [25, 50, 10], 200), ("B", [40, 30, 10], 10)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": format!("Part{name}"), "grounded": false}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": format!("Part{name}:1"), "translate": [at, 0, 0], "capture": true}));
    }
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "factor": 2, "about": {"face": [30, 15, 10]}}));
    let got = own_bounds(&s, "B");
    let want = (Vec3::new(-20.0, -15.0, -10.0), Vec3::new(60.0, 45.0, 10.0));
    assert!(near(got.0, want.0) && near(got.1, want.1), "{got:?}, want {want:?}");
    let a = own_bounds(&s, "A");
    assert!(near(a.0, Vec3::ZERO) && near(a.1, Vec3::new(25.0, 50.0, 10.0)), "A changed: {a:?}");
}

/// Scale about a corner, the top face or the middle of a top edge of a part's 40 x 30 x 10 block,
/// picked where the part is shown, with the part, the root or another component active, the moves
/// captured or not: the block doubles about the corner (40, 30, 10), the face's centre
/// (20, 15, 10) or the edge's middle (20, 30, 10) of its own frame, as it does in the part left
/// where it was. The pick stayed in the world and was looked for in
/// the block's own frame, so the block grew about some other point of the part.
#[test]
fn scale_about_a_pick_on_a_moved_and_turned_part_is_about_that_pick() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    };
    let (corner, middle, top) = (Vec3::new(40.0, 30.0, 10.0), Vec3::new(20.0, 30.0, 10.0), Vec3::new(20.0, 15.0, 10.0));
    let cases = [
        ("vertex", corner, corner, (Vec3::new(-40.0, -30.0, -10.0), Vec3::new(40.0, 30.0, 10.0))),
        ("face", top, top, (Vec3::new(-20.0, -15.0, -10.0), Vec3::new(60.0, 45.0, 10.0))),
        // Picked 10 mm from the corner, the edge stands for its middle.
        ("edge", Vec3::new(10.0, 30.0, 10.0), middle, (Vec3::new(-20.0, -30.0, -10.0), Vec3::new(60.0, 30.0, 10.0))),
    ];
    for (key, pick, at, want) in cases {
        let about = |frame: &solidcraft_doc::Mat| {
            let point = shown(frame, pick.x, pick.y, pick.z);
            if key == "edge" { json!({"edge": point, "snap": "middle"}) } else { json!({key: point}) }
        };
        let (mut flat, frame) = turned_part(block, false, (Active::Part, true));
        run(&mut flat, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "about": about(&frame)}));
        let got = own_bounds(&flat, "Block");
        assert!(near(got.0, want.0) && near(got.1, want.1), "{key} in place: {got:?}, want {want:?}");
        for placing in PLACINGS {
            let (mut s, frame) = turned_part(block, true, placing);
            run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "about": about(&frame)}));
            let got = own_bounds(&s, "Block");
            assert!(near(got.0, want.0) && near(got.1, want.1), "{key}, {placing:?}: {got:?}, want {want:?}");
            // Edit Feature gives the pick back as it was saved: tripled about the same point, the
            // block spans -2 at to 3 (40, 30, 10) - 2 at.
            let definition = run(&mut s, "timeline.inspect", json!({"feature": "Scale1"}))["definition"].clone();
            let saved = definition["about"]["at"].clone();
            assert!(saved.get("type").is_some(), "{definition}");
            run(
                &mut s,
                "timeline.redefine",
                json!({"feature": "Scale1", "command": "solid.scale", "params": {"bodies": ["Block"], "factor": 3, "about": saved}}),
            );
            let got = own_bounds(&s, "Block");
            let want = (at * -2.0, Vec3::new(120.0, 90.0, 30.0) - at * 2.0);
            assert!(near(got.0, want.0) && near(got.1, want.1), "{key}, {placing:?}, edited: {got:?}, want {want:?}");
            // And the reference keeps the point it was saved with.
            let now = run(&mut s, "timeline.inspect", json!({"feature": "Scale1"}))["definition"]["about"]["at"].clone();
            assert_eq!(now, definition["about"]["at"], "{key}, {placing:?}: the saved pick");
        }
    }
}

/// Scale about a construction point (#39319), with the part, the root or another component active:
/// a 40 x 30 x 10 block doubles about the point at its corner (40, 30, 10), wherever its part is
/// placed, and the Scale keeps the point itself, not where it was.
#[test]
fn scale_about_a_construction_point_of_a_moved_and_turned_part_is_about_that_point() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(s, "construct.point.vertex", json!({"point": {"vertex": [40, 30, 10]}, "name": "Pin"}));
    };
    let want = (Vec3::new(-40.0, -30.0, -10.0), Vec3::new(40.0, 30.0, 10.0));
    for placing in PLACINGS {
        let (mut s, _) = turned_part(build, true, placing);
        run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "about": {"construct_point": "Pin"}}));
        let got = own_bounds(&s, "Block");
        assert!(near(got.0, want.0) && near(got.1, want.1), "{placing:?}: {got:?}, want {want:?}");
        let at = run(&mut s, "timeline.inspect", json!({"feature": "Scale1"}))["definition"]["about"]["at"].clone();
        assert_eq!(at["type"], "construct_point", "{placing:?}: {at}");
    }
}

/// Two parts placed apart: Block (40 x 30 x 10) at x = 10, and Post (5 x 5 x 5) from x = 100 of its
/// own part, which is moved 100 along x, with the points Pin at its corner (100, 0, 0) and End at
/// (105, 0, 0). Pin is shown at (200, 0, 0), which is (190, 0, 0) for the block, and End 5 mm
/// further.
fn block_and_pin() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "PartBlock", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "PartPost", "grounded": false}));
    let post = json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new", "body_name": "Post"});
    run(&mut s, "solid.box", post);
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [100, 0, 0]}, "name": "Pin"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [105, 0, 0]}, "name": "End"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for (part, x) in [("PartBlock:1", 10), ("PartPost:1", 100)] {
        run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [x, 0, 0], "capture": true}));
    }
    s
}

/// A block scaled about a construction point or the middle of an edge of another part grows about
/// the point where it is shown (#39319), follows it as either part moves, and does so after saving
/// and opening.
///
/// Doubled about x = 190 of its own frame, the block runs from 2 * 0 - 190 to 2 * 40 - 190. Pin's
/// own x of 100 would put it at -100 to -20. The middle of the post's 5 mm edge along x is 2.5 mm
/// further, at x = 192.5.
#[test]
fn scale_about_a_point_of_another_part_is_about_the_point_shown() {
    let along = |s: &Session| {
        let (low, high) = own_bounds(s, "Block");
        assert!(low.y.abs() < 1e-6 && low.z.abs() < 1e-6 && (high.y - 60.0).abs() < 1e-6 && (high.z - 20.0).abs() < 1e-6, "{low:?} {high:?}");
        (low.x, high.x)
    };
    let is = |got: (f64, f64), low: f64, what: &str| {
        assert!((got.0 - low).abs() < 1e-6 && (got.1 - low - 80.0).abs() < 1e-6, "{what}: {got:?}, want {low} to {}", low + 80.0);
    };
    let points = [(json!({"construct_point": "Pin"}), 0.0), (json!({"edge": [202.5, 0, 0], "snap": "middle"}), 2.5)];
    for (active, (about, on)) in ["root", "PartBlock", "PartPost"].into_iter().flat_map(|active| points.iter().map(move |point| (active, point))) {
        let what = format!("{about}, {active} active");
        let mut s = block_and_pin();
        run(&mut s, "component.activate", json!({"component": active}));
        run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "about": about}));
        is(along(&s), -190.0 - on, &what);
        run(&mut s, "component.activate", json!({"component": "root"}));
        // The post 30 mm further away, then the block 5 mm nearer to it.
        run(&mut s, "occurrence.move", json!({"occurrence": "PartPost:1", "translate": [30, 0, 0], "capture": true}));
        is(along(&s), -220.0 - on, &what);
        run(&mut s, "occurrence.move", json!({"occurrence": "PartBlock:1", "translate": [5, 0, 0], "capture": true}));
        is(along(&s), -215.0 - on, &what);
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        is(along(&opened), -215.0 - on, &what);
        run(&mut opened, "occurrence.move", json!({"occurrence": "PartPost:1", "translate": [-30, 0, 0], "capture": true}));
        is(along(&opened), -185.0 - on, &what);
    }
}

/// Bodies of two parts scaled together about a point are scaled as one where they stand (#39319).
/// Near, 40 x 30 x 10, has a corner at the origin and the point Zero there. Far, as large, is in a
/// part moved 200 along x, first turned a quarter turn about z in the second half.
///
/// Halved about x = 0, Near runs from 0 to 20 and Far from 200 / 2 to 240 / 2; about the middle of
/// Near's edge, at x = 20, from 10 to 30 and from 110 to 130. The turned Far is at 170 to 200 in x
/// and 0 to 40 in y. Halved along the first body's x alone, with Near first it runs from 85 to 100 and
/// keeps its y; Far's own x is the y shown, so with Far first both are halved along that.
#[test]
fn bodies_of_two_parts_scaled_about_a_point_are_scaled_where_they_stand() {
    let near_and_far = |turned: bool| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "PartNear", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Near"}));
        run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [0, 0, 0]}, "name": "Zero"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "PartFar", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Far"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        if turned {
            run(&mut s, "occurrence.move", json!({"occurrence": "PartFar:1", "axis": [0, 0, 1], "angle": "90 deg", "capture": true}));
        }
        run(&mut s, "occurrence.move", json!({"occurrence": "PartFar:1", "translate": [200, 0, 0], "space": "world", "capture": true}));
        s
    };
    let fills = |s: &Session, body: &str, low: [f64; 3], high: [f64; 3], what: &str| {
        let got = world_bbox(s, body);
        assert!(near(got.0, Vec3::from(low)) && near(got.1, Vec3::from(high)), "{what}, {body}: {got:?}, want {low:?} to {high:?}");
    };
    let points = [
        (json!({"construct_point": "Zero"}), 0.0),
        (json!({"edge": [10, 0, 0], "snap": "middle"}), 10.0),
        // Near's corners (#40625).
        (json!({"vertex": [0, 0, 0]}), 0.0),
        (json!({"vertex": [40, 0, 0]}), 20.0),
    ];
    for (about, x) in points {
        let what = about.to_string();
        let mut s = near_and_far(false);
        run(&mut s, "solid.scale", json!({"bodies": ["Near", "Far"], "factor": 0.5, "about": about}));
        fills(&s, "Near", [x, 0.0, 0.0], [x + 20.0, 15.0, 5.0], &what);
        fills(&s, "Far", [x + 100.0, 0.0, 0.0], [x + 120.0, 15.0, 5.0], &what);
        // Far 30 further is 15 further once halved, before and after opening the design again.
        run(&mut s, "occurrence.move", json!({"occurrence": "PartFar:1", "translate": [30, 0, 0], "capture": true}));
        let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&s, &opened] {
            fills(s, "Near", [x, 0.0, 0.0], [x + 20.0, 15.0, 5.0], &what);
            fills(s, "Far", [x + 115.0, 0.0, 0.0], [x + 135.0, 15.0, 5.0], &what);
        }
    }
    let halved_along_x = |bodies: [&str; 2]| {
        let mut s = near_and_far(true);
        fills(&s, "Far", [170.0, 0.0, 0.0], [200.0, 40.0, 10.0], "turned");
        run(&mut s, "solid.scale", json!({"bodies": bodies, "factors": [0.5, 1, 1], "about": {"construct_point": "Zero"}}));
        s
    };
    let s = halved_along_x(["Near", "Far"]);
    fills(&s, "Near", [0.0; 3], [20.0, 30.0, 10.0], "Near first");
    fills(&s, "Far", [85.0, 0.0, 0.0], [100.0, 40.0, 10.0], "Near first");
    let s = halved_along_x(["Far", "Near"]);
    fills(&s, "Near", [0.0; 3], [40.0, 15.0, 10.0], "Far first");
    fills(&s, "Far", [170.0, 0.0, 0.0], [200.0, 20.0, 10.0], "Far first");
}

/// A Scale saved before it took a construction point from where its part is placed keeps its
/// result (#39319): opened, and edited with the same point, it still reads the point's own
/// coordinates as the block's, so x = 100: doubled about it the block runs from 2 * 0 - 100, and
/// tripled from 3 * 0 - 2 * 100. Another point is a new pick, given by a redefine or by an edit of
/// the saved values, which has it in its own part: End at 105 is at x = 195 of the block, and the
/// middle of the post's edge at 102.5 is at x = 192.5.
#[test]
fn an_older_scale_about_a_construction_point_of_another_part_keeps_its_result() {
    let mut s = block_and_pin();
    run(&mut s, "solid.scale", json!({"bodies": ["Block"], "factor": 2, "about": {"construct_point": "Pin"}}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let scale = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Scale1").unwrap();
    let about = scale["about"].as_object_mut().unwrap();
    assert_eq!(about.remove("placed"), Some(json!(true)), "{about:?}");
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let along = |s: &Session| (own_bounds(s, "Block").0.x, own_bounds(s, "Block").1.x);
    let is = |got: (f64, f64), want: (f64, f64)| (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6;
    assert!(is(along(&old), (-100.0, -20.0)), "opened: {:?}", along(&old));
    let middle = json!({"type": "snap", "of": {"type": "edge", "at": [101, 0, 0]}, "kind": "middle", "at": [102.5, 0, 0]});
    for (at, tripled, x) in
        [(json!({"type": "construct_point", "feature": s.doc.find_feature("End").unwrap().id}), -390.0, 195.0), (middle, -385.0, 192.5)]
    {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        run(&mut s, "timeline.edit", json!({"feature": "Scale1", "set": {"factor": "3"}}));
        assert!(is(along(&s), (-200.0, -80.0)), "the factor edited: {:?}", along(&s));
        run(&mut s, "timeline.edit", json!({"feature": "Scale1", "set": {"about.at": at}}));
        assert!(is(along(&s), (tripled, tripled + 120.0)), "the point edited to {at}, x = {x}: {:?}", along(&s));
        run(&mut s, "timeline.edit", json!({"feature": "Scale1", "set": {"factor": "2"}}));
        assert!(is(along(&s), (-x, 80.0 - x)), "and the factor again, x = {x}: {:?}", along(&s));
    }
    let kept = run(&mut old, "timeline.inspect", json!({"feature": "Scale1"}))["definition"]["about"]["at"].clone();
    let redefine = |s: &mut Session, about: Value| {
        run(
            s,
            "timeline.redefine",
            json!({"feature": "Scale1", "command": "solid.scale", "params": {"bodies": ["Block"], "factor": 3, "about": about}}),
        )
    };
    redefine(&mut old, kept);
    assert!(is(along(&old), (-200.0, -80.0)), "edited: {:?}", along(&old));
    // About another point it is a new pick: tripled about x = 195, from 3 * 0 - 2 * 195.
    redefine(&mut old, json!({"construct_point": "End"}));
    assert!(is(along(&old), (-390.0, -270.0)), "another point: {:?}", along(&old));
}

/// Plate (40 x 30 x 10, from its part's origin) in PartPlate, and in PartPost a Post (10 x 10 x 20)
/// from (60, 0, 0), a Pin (radius 4, 20 high) about (80, 5) and the point p1 of a sketch at (90, 5).
/// Each part is turned a quarter turn about Z when told to and then moved along x. With the frame
/// PartPost shows in; the root is active.
fn plate_and_post(plate: (bool, f64), post: (bool, f64)) -> (Session, solidcraft_doc::Mat) {
    let mut s = Session::default();
    let place = |s: &mut Session, part: &str, (turned, x): (bool, f64)| {
        if turned {
            run(s, "occurrence.move", json!({"occurrence": part, "axis": [0, 0, 1], "angle": "90 deg", "space": "world", "capture": true}));
        }
        run(s, "occurrence.move", json!({"occurrence": part, "translate": [x, 0, 0], "space": "world", "capture": true}));
    };
    run(&mut s, "component.create", json!({"name": "PartPlate", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    place(&mut s, "PartPlate:1", plate);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "PartPost", "grounded": false}));
    let size = json!({"length": 10, "width": 10, "height": 20, "corner": [60, 0, 0], "operation": "new", "body_name": "Post"});
    run(&mut s, "solid.box", size);
    run(&mut s, "solid.cylinder", json!({"base": [80, 5, 0], "radius": 4, "height": 20, "operation": "new", "body_name": "Pin"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut s, "sketch.point", json!({"point": [90, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    place(&mut s, "PartPost:1", post);
    let frame = s.active_component_frame();
    run(&mut s, "component.activate", json!({"component": "root"}));
    (s, frame)
}

/// Fails unless Plate fills `low` to `high` where it is shown.
#[track_caller]
fn plate_fills(s: &Session, low: [f64; 3], high: [f64; 3], what: &str) {
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let got = world_bbox(s, "Plate");
    assert!(near(got.0, v(low)) && near(got.1, v(high)), "{what}: {got:?}, want {low:?} to {high:?}");
}

/// Doubled about a point b, a body takes a point p to 2 p - b. The plate from (0, 0, 0) to
/// (40, 30, 10) then runs from -b to (80, 60, 20) - b (#40625). The post stands where b is told
/// here; its own coordinates, read before, are 100 mm off, and turned.
///
/// The Scale follows the post and the plate as they move, through Undo and Redo and after saving and
/// opening.
#[test]
fn scale_about_a_corner_or_a_face_of_a_moved_part_is_about_where_it_is_shown() {
    let scale = |s: &mut Session, about: Value| run(s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "about": about}));
    // The post's corner, 60 + 100 along x.
    let (mut s, _) = plate_and_post((false, 0.0), (false, 100.0));
    scale(&mut s, json!({"vertex": [160, 0, 0]}));
    let scaled = ([-160.0, 0.0, 0.0], [-80.0, 60.0, 20.0]);
    plate_fills(&s, scaled.0, scaled.1, "the corner");
    run(&mut s, "edit.undo", json!({}));
    plate_fills(&s, [0.0; 3], [40.0, 30.0, 10.0], "undone");
    run(&mut s, "edit.redo", json!({}));
    plate_fills(&s, scaled.0, scaled.1, "done again");
    // The post 30 further, so its corner at 190; back; then the plate 30 further, from 30 to 70:
    // 2 * 30 - 160 to 2 * 70 - 160.
    let along = |s: &mut Session, part: &str, x: i32| {
        run(s, "occurrence.move", json!({"occurrence": part, "translate": [x, 0, 0], "capture": true}));
    };
    along(&mut s, "PartPost:1", 30);
    plate_fills(&s, [-190.0, 0.0, 0.0], [-110.0, 60.0, 20.0], "the post moved again");
    run(&mut s, "edit.undo", json!({}));
    plate_fills(&s, scaled.0, scaled.1, "the post back");
    along(&mut s, "PartPlate:1", 30);
    plate_fills(&s, [-100.0, 0.0, 0.0], [-20.0, 60.0, 20.0], "the plate moved after");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    plate_fills(&opened, [-100.0, 0.0, 0.0], [-20.0, 60.0, 20.0], "opened");
    along(&mut opened, "PartPost:1", 30);
    plate_fills(&opened, [-130.0, 0.0, 0.0], [-50.0, 60.0, 20.0], "opened, the post moved");

    // The middle of the post's top, (65, 5, 20) + 100 along x.
    let (mut s, _) = plate_and_post((false, 0.0), (false, 100.0));
    scale(&mut s, json!({"face": [163, 4, 20]}));
    plate_fills(&s, [-165.0, -5.0, -20.0], [-85.0, 55.0, 0.0], "the top");

    // Turned a quarter turn, the corner (60, 0, 0) is at (0, 60, 0), and moved at (100, 60, 0).
    let (mut s, _) = plate_and_post((false, 0.0), (true, 100.0));
    scale(&mut s, json!({"vertex": [100, 60, 0]}));
    plate_fills(&s, [-100.0, -60.0, 0.0], [-20.0, 0.0, 20.0], "the corner of the turned post");

    // The plate moved and not the post: from 10 to 50 about the corner at 60, 2 * 10 - 60 to
    // 2 * 50 - 60.
    let (mut s, _) = plate_and_post((false, 10.0), (false, 0.0));
    scale(&mut s, json!({"vertex": [60, 0, 0]}));
    plate_fills(&s, [-40.0, 0.0, 0.0], [40.0, 60.0, 20.0], "the plate moved");
}

/// Every reference a Scale takes on another part is a point where that part is shown, whichever
/// part is placed how and whichever is active (#40625): a corner, a flat face's middle, a round
/// edge's centre, a round face's end, a sketch point, the middle of an edge, and a point given by
/// its place, which is on no part. The plate's box, where it is shown, goes from p to 2 p - b.
#[test]
fn scale_takes_every_reference_on_another_part_where_it_is_shown() {
    // How a reference is given, where it is picked and what it is about, in the post's own part.
    let references = [
        ("vertex", [60.0, 0.0, 0.0], [60.0, 0.0, 0.0]),
        ("face", [63.0, 4.0, 20.0], [65.0, 5.0, 20.0]),
        ("edge", [84.0, 5.0, 20.0], [80.0, 5.0, 20.0]),
        ("face", [76.0, 5.0, 18.0], [80.0, 5.0, 20.0]),
        ("middle", [62.0, 0.0, 0.0], [65.0, 0.0, 0.0]),
        ("sketch", [0.0; 3], [90.0, 5.0, 0.0]),
        ("point", [60.0, 0.0, 0.0], [60.0, 0.0, 0.0]),
    ];
    let placings = [((false, 0.0), (false, 100.0)), ((false, 10.0), (false, 0.0)), ((true, 30.0), (false, 100.0)), ((true, 30.0), (true, 100.0))];
    for (plate, post) in placings {
        for active in ["root", "PartPlate", "PartPost"] {
            for (kind, [x, y, z], [bx, by, bz]) in references {
                let what = format!("{kind} at {bx}, plate {plate:?}, post {post:?}, {active} active");
                let (mut s, frame) = plate_and_post(plate, post);
                let (low, high) = world_bbox(&s, "Plate");
                run(&mut s, "component.activate", json!({"component": active}));
                let about = match kind {
                    "sketch" => json!({"sketch": "Marks", "point": "p1"}),
                    "middle" => json!({"edge": shown(&frame, x, y, z), "snap": "middle"}),
                    _ => json!({kind: shown(&frame, x, y, z)}),
                };
                run(&mut s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "about": about}));
                let b = solidcraft_doc::apply_point(&frame, Vec3::new(bx, by, bz));
                let got = world_bbox(&s, "Plate");
                assert!(near(got.0, low * 2.0 - b) && near(got.1, high * 2.0 - b), "{what}: {got:?}, about {b:?}");
            }
        }
    }
}

/// `scale-about-a-moved-part-0.72.0.sc`: 0.72.0 scaled a plate by 2 about the corner (60, 0, 0) of a
/// post whose part is moved 100 along x. The corner is shown at x = 160, and 0.72.0 read it at 60,
/// so it saved the plate from -60 to 20. The design opens and rebuilds as it was saved (#40625), and
/// keeps that when the Scale is edited with the same corner: tripled, from 0 - 2 * 60 to 120 - 2 * 60.
/// The corner picked again is taken where it is shown: from 0 - 2 * 160.
#[test]
fn a_scale_about_a_moved_part_saved_by_0_72_0_opens_as_it_was_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/scale-about-a-moved-part-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    s.refresh();
    let saved = ([-60.0, 0.0, 0.0], [20.0, 60.0, 20.0]);
    plate_fills(&s, saved.0, saved.1, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    plate_fills(&s, saved.0, saved.1, "computed again");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    plate_fills(&again, saved.0, saved.1, "saved and opened again");
    run(&mut again, "occurrence.move", json!({"occurrence": "Post part:1", "translate": [30, 0, 0], "capture": true}));
    plate_fills(&again, saved.0, saved.1, "the post moved");
    // Another corner given by an edit of the saved values, (60, 0, 20) of the post's own part, is
    // shown at (160, 0, 20): doubled about it, from 0 - 160 and 0 - 20.
    let mut edited = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let corner = json!({"about.at": {"at": [60, 0, 20], "edges": null}});
    run(&mut edited, "timeline.edit", json!({"feature": "Scale1", "set": corner}));
    plate_fills(&edited, [-160.0, 0.0, -20.0], [-80.0, 60.0, 0.0], "another corner by an edit");
    let kept = run(&mut s, "timeline.inspect", json!({"feature": "Scale1"}))["definition"]["about"]["at"].clone();
    let redefine = |s: &mut Session, about: Value| {
        let params = json!({"bodies": ["Plate"], "factor": 3, "about": about});
        run(s, "timeline.redefine", json!({"feature": "Scale1", "command": "solid.scale", "params": params}));
    };
    redefine(&mut s, kept);
    plate_fills(&s, [-120.0, 0.0, 0.0], [0.0, 90.0, 30.0], "edited with the same corner");
    redefine(&mut s, json!({"vertex": [160, 0, 20]}));
    plate_fills(&s, [-320.0, 0.0, -40.0], [-200.0, 90.0, -10.0], "another corner");
}

/// A 40 x 30 x 10 plate in the root and a 10 x 10 x 20 post at (60, 0, 0) of a part moved 100 along
/// x, so shown from 160 to 170.
fn plate_and_moved_post() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Post part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [60, 0, 0], "body_name": "Post"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Post part:1", "translate": [100, 0, 0], "capture": true}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Plate"}));
    s
}

fn body_fills(s: &Session, body: &str, low: [f64; 3], high: [f64; 3], what: &str) {
    let got = world_bbox(s, body);
    assert!(near(got.0, Vec3::from(low)) && near(got.1, Vec3::from(high)), "{what}, {body}: {got:?}, want {low:?} to {high:?}");
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// Bodies of two parts are scaled as one where the parts are shown (#40872), whichever is named
/// first and whichever part is active. A point x goes to 2x - b about b: about the origin the plate
/// runs from 0 to 80 and the post from 320 to 340; about the centre of the box from 0 to 170,
/// b = (85, 15, 10), from -85 to -5 and from 235 to 255; about (160, 0, 0) from -160 to -80 and
/// from 160 to 180. Each was scaled by the same numbers in its own part: the post came to 220, 185
/// and 60. The post's part 30 further, the post is 60 further about the origin, and about the
/// centre b = 100 the plate runs from -100 to -20 and the post from 280 to 300.
#[test]
fn bodies_of_two_parts_are_scaled_as_one_where_the_parts_are_placed() {
    let origin = [([0.0; 3], [80.0, 60.0, 20.0]), ([320.0, 0.0, 0.0], [340.0, 20.0, 40.0])];
    let centre = [([-85.0, -15.0, -10.0], [-5.0, 45.0, 10.0]), ([235.0, -15.0, -10.0], [255.0, 5.0, 30.0])];
    let typed = [([-160.0, 0.0, 0.0], [-80.0, 60.0, 20.0]), ([160.0, 0.0, 0.0], [180.0, 20.0, 40.0])];
    let far_origin = [origin[0], ([380.0, 0.0, 0.0], [400.0, 20.0, 40.0])];
    let far_centre = [([-100.0, -15.0, -10.0], [-20.0, 45.0, 10.0]), ([280.0, -15.0, -10.0], [300.0, 5.0, 30.0])];
    let cases = [
        (json!({}), origin, Some(far_origin)),
        (json!({"about": {"type": "origin"}}), origin, Some(far_origin)),
        (json!({"origin": [0, 0, 0]}), origin, None),
        (json!({"about": "centre"}), centre, Some(far_centre)),
        (json!({"origin": [160, 0, 0]}), typed, None),
        (json!({"about": {"point": [160, 0, 0]}}), typed, None),
    ];
    let fill = |s: &Session, [plate, post]: [([f64; 3], [f64; 3]); 2], what: &str| {
        body_fills(s, "Plate", plate.0, plate.1, what);
        body_fills(s, "Post", post.0, post.1, what);
    };
    for (about, wanted, far) in cases {
        for (bodies, active) in [(["Plate", "Post"], "root"), (["Post", "Plate"], "root"), (["Plate", "Post"], "Post part")] {
            let what = format!("{about}, {bodies:?}, {active} active");
            let mut s = plate_and_moved_post();
            run(&mut s, "component.activate", json!({"component": active}));
            let mut scale = about.clone();
            scale["bodies"] = json!(bodies);
            scale["factor"] = json!(2);
            run(&mut s, "solid.scale", scale);
            fill(&s, wanted, &what);
            run(&mut s, "edit.undo", json!({}));
            body_fills(&s, "Post", [160.0, 0.0, 0.0], [170.0, 10.0, 20.0], &what);
            run(&mut s, "edit.redo", json!({}));
            fill(&s, wanted, &what);
            fill(&reopened(&s), wanted, &what);
            if let Some(far) = far {
                run(&mut s, "occurrence.move", json!({"occurrence": "Post part:1", "translate": [30, 0, 0], "capture": true}));
                fill(&s, far, &what);
                fill(&reopened(&s), far, &what);
            }
        }
    }
}

/// Copies of bodies of two parts and of their Scale, pasted 500 along y, are the originals 500
/// further, scaled about the origin or their centre.
#[test]
fn a_copy_of_a_scale_of_two_parts_lies_as_the_original_does() {
    for about in [json!({}), json!({"about": "centre"})] {
        let mut s = plate_and_moved_post();
        let mut scale = about.clone();
        scale["bodies"] = json!(["Plate", "Post"]);
        scale["factor"] = json!(2);
        run(&mut s, "solid.scale", scale);
        let features: Vec<Value> = s.doc.features.iter().filter(|f| f.name.starts_with("Box") || f.name == "Scale1").map(|f| json!(f.id)).collect();
        assert_eq!(features.len(), 3);
        run(&mut s, "timeline.copy", json!({"features": features}));
        run(&mut s, "timeline.paste", json!({"component": "root", "translate": [0, 500, 0]}));
        for body in ["Plate", "Post"] {
            let (was, copy) = (world_bbox(&s, body), world_bbox(&s, &format!("{body} (2)")));
            let along = Vec3::new(0.0, 500.0, 0.0);
            assert!(near(copy.0, was.0 + along) && near(copy.1, was.1 + along), "{about}, {body}: {copy:?}, the original {was:?}");
        }
    }
}

/// The centre of bodies of parts turned otherwise is the same whichever is named first (#40872): that
/// of the box along the design's axes. Tilted, a cube of 2 about the origin, is in a part turned 45
/// degrees about z, so it runs to r = sqrt 2 along x and y; Straight, as large, is about (10, 4, 0).
/// The box from (-r, -r) to (11, 5) has its centre at ((11 - r) / 2, (5 - r) / 2) = (4.793, 1.793).
/// Along Tilted's own axes it was at (5.293, 2). Doubled about c, a body from p to q goes from
/// 2p - c to 2q - c.
///
/// Both parts are in a third, which is then turned 45 degrees too: Tilted stands square, from -1 to 1,
/// and Straight, about (6, 14) / r, runs to r along x and y. Two bodies of that third part itself, one
/// kept turned in it as a body moved there from a part once was, are where those of the two parts are.
#[test]
fn the_centre_of_bodies_of_turned_parts_is_the_same_whichever_is_named_first() {
    let r = 2f64.sqrt();
    let doubled = |s: &Session, tilted: ([f64; 2], f64), straight: ([f64; 2], f64), what: &str| {
        let ends = |([x, y], half): ([f64; 2], f64)| (Vec3::new(x - half, y - half, -1.0), Vec3::new(x + half, y + half, 1.0));
        let (a, b) = (ends(tilted), ends(straight));
        let c = (a.0.min(b.0) + a.1.max(b.1)) * 0.5;
        for (body, (low, high)) in [("Tilted", a), ("Straight", b)] {
            let got = world_bbox(s, body);
            let want = (low * 2.0 - c, high * 2.0 - c);
            assert!(near(got.0, want.0) && near(got.1, want.1), "{what}, {body}: {got:?}, want {want:?}, about {c:?}");
        }
    };
    let orders = [["Tilted", "Straight"], ["Straight", "Tilted"]];
    for (bodies, two_parts) in orders.into_iter().flat_map(|bodies| [(bodies, true), (bodies, false)]) {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Both", "grounded": false}));
        for (body, corner) in [("Tilted", [-1, -1, -1]), ("Straight", [9, 3, -1])] {
            if two_parts {
                run(&mut s, "component.create", json!({"name": format!("Part{body}"), "parent": "Both", "grounded": false}));
            }
            let cube = json!({"length": 2, "width": 2, "height": 2, "corner": corner, "operation": "new", "body_name": body});
            run(&mut s, "solid.box", cube);
        }
        let turn = |s: &mut Session, part: &str| {
            run(s, "occurrence.move", json!({"occurrence": part, "axis": [0, 0, 1], "angle": "45 deg", "space": "world", "capture": true}));
        };
        if two_parts {
            run(&mut s, "component.activate", json!({"component": "root"}));
            turn(&mut s, "PartTilted:1");
        } else {
            let turned = solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_4);
            s.doc_mut().body_offsets.insert("Tilted".into(), turned);
            s.refresh();
        }
        run(&mut s, "solid.scale", json!({"bodies": bodies, "factor": 2, "about": "centre"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let what = format!("{} first, of two parts: {two_parts}", bodies[0]);
        doubled(&s, ([0.0, 0.0], r), ([10.0, 4.0], 1.0), &what);
        doubled(&reopened(&s), ([0.0, 0.0], r), ([10.0, 4.0], 1.0), &what);
        // Turned together the parts stand to each other as they did, and the box is another one.
        turn(&mut s, "Both:1");
        let (tilted, straight) = (([0.0, 0.0], 1.0), ([6.0 / r, 14.0 / r], r));
        doubled(&s, tilted, straight, &format!("{what}, turned together"));
        doubled(&reopened(&s), tilted, straight, &format!("{what}, turned together and opened"));
    }
}

/// A Scale pasted without all of its bodies keeps the point it is about (#40872): of a Scale of two
/// parts about the design origin, the copy pasted 500 along y is about that origin still. On its own
/// it doubles the plate and the post again, from 0 to 160 and from 640 to 680; with the plate it
/// doubles the plate's copy, which stands at y = 500, to y = 1000, whichever of the two is named first.
#[test]
fn a_scale_of_two_parts_pasted_without_its_bodies_stays_about_the_design_origin() {
    for bodies in [["Plate", "Post"], ["Post", "Plate"]] {
        for with_plate in [false, true] {
            let what = format!("{bodies:?}, with the plate: {with_plate}");
            let mut s = plate_and_moved_post();
            let plate = s.doc.features.iter().rev().find(|f| f.name.starts_with("Box")).unwrap().id;
            run(&mut s, "solid.scale", json!({"bodies": bodies, "factor": 2}));
            let scale = s.doc.find_feature("Scale1").unwrap().id;
            let copied = if with_plate { json!([plate, scale]) } else { json!([scale]) };
            run(&mut s, "timeline.copy", json!({"features": copied}));
            run(&mut s, "timeline.paste", json!({"component": "root", "translate": [0, 500, 0]}));
            body_fills(&s, "Post", [640.0, 0.0, 0.0], [680.0, 40.0, 80.0], &what);
            if with_plate {
                body_fills(&s, "Plate", [0.0; 3], [80.0, 60.0, 20.0], &what);
                body_fills(&s, "Plate (2)", [0.0, 1000.0, 0.0], [80.0, 1060.0, 20.0], &what);
            } else {
                body_fills(&s, "Plate", [0.0; 3], [160.0, 120.0, 40.0], &what);
            }
        }
    }
}

/// A Scale of the post alone, about no point, given other bodies is as one made of them (#40872): of
/// two parts it is about the design origin, so the plate runs to 80 and the post from 320, whichever is
/// named first. It took the origin of the first one's part, x = 100 for the post. A point given with
/// the bodies counts: (0, 0, 0) of the saved values is that part's origin, and (100, 0, 0) of the
/// command is there too. The post alone again is about its part's origin, as it was.
#[test]
fn a_scale_given_bodies_of_other_parts_is_about_the_origin_a_new_one_is_about() {
    let about_design = [(0.0, 80.0), (320.0, 340.0)];
    let about_post_part = [(-100.0, -20.0), (220.0, 240.0)];
    let post_alone = [(0.0, 40.0), (220.0, 240.0)];
    let along = |s: &Session, wanted: [(f64, f64); 2], what: &str| {
        for (body, (low, high)) in ["Plate", "Post"].into_iter().zip(wanted) {
            let got = world_bbox(s, body);
            assert!((got.0.x - low).abs() < 1e-6 && (got.1.x - high).abs() < 1e-6, "{what}, {body}: {got:?}, want x {low} to {high}");
        }
    };
    let edit = |s: &mut Session, set: Value| {
        run(s, "timeline.edit", json!({"feature": "Scale1", "set": set}));
    };
    let redefine = |s: &mut Session, mut params: Value| {
        params["factor"] = json!(2);
        run(s, "timeline.redefine", json!({"feature": "Scale1", "command": "solid.scale", "params": params}));
    };
    let mut made = plate_and_moved_post();
    run(&mut made, "solid.scale", json!({"bodies": ["Post"], "factor": 2}));
    along(&made, post_alone, "the post alone");
    for bodies in [json!(["Plate", "Post"]), json!(["Post", "Plate"])] {
        let mut s = reopened(&made);
        edit(&mut s, json!({"bodies": bodies}));
        along(&s, about_design, &format!("edited to {bodies}"));
        edit(&mut s, json!({"factor": "2"}));
        along(&reopened(&s), about_design, &format!("edited to {bodies}, and again"));
        edit(&mut s, json!({"bodies": ["Post"]}));
        along(&s, post_alone, &format!("edited to {bodies}, and back"));
        redefine(&mut s, json!({"bodies": bodies}));
        along(&s, about_design, &format!("redefined with {bodies}"));
        redefine(&mut s, json!({"bodies": bodies}));
        along(&s, about_design, &format!("redefined with {bodies} twice"));
        redefine(&mut s, json!({"bodies": ["Post"]}));
        along(&s, post_alone, &format!("redefined with {bodies}, and back"));
        redefine(&mut s, json!({"bodies": bodies, "origin": [100, 0, 0]}));
        along(&s, about_post_part, &format!("redefined with {bodies} and a point"));
    }
    let mut s = reopened(&made);
    edit(&mut s, json!({"bodies": ["Post", "Plate"], "origin": [0, 0, 0]}));
    along(&s, about_post_part, "edited with a point");
}

/// One body, and bodies of one part, are scaled as they were before bodies of several parts were
/// scaled as one (#40872). The post alone, shown from 160 to 170, came to these places in 0.72.0:
/// without a point about its own part's origin, at x = 100. Two bodies of a part moved and turned
/// come out the same to the last bit with `placed` and without it, which is how older designs are read.
#[test]
fn bodies_of_one_part_are_scaled_as_they_were() {
    let alone = [
        (json!({}), 220.0),
        (json!({"about": {"type": "origin"}}), 220.0),
        (json!({"origin": [0, 0, 0]}), 320.0),
        (json!({"origin": [160, 0, 0]}), 160.0),
        (json!({"about": {"point": [160, 0, 0]}}), 160.0),
        (json!({"about": "centre"}), 155.0),
    ];
    for (about, x) in alone {
        let mut s = plate_and_moved_post();
        let mut scale = about.clone();
        scale["bodies"] = json!(["Post"]);
        scale["factor"] = json!(2);
        run(&mut s, "solid.scale", scale);
        let got = world_bbox(&s, "Post");
        assert!((got.0.x - x).abs() < 1e-6 && (got.1.x - x - 20.0).abs() < 1e-6, "{about}: {got:?}, want x from {x}");
        plate_fills(&s, [0.0; 3], [40.0, 30.0, 10.0], "not scaled");
    }
    for about in [json!({}), json!({"about": "centre"}), json!({"origin": [13, 7, 3]}), json!({"about": {"point": [13, 7, 3]}})] {
        for factor in [json!({"factor": 2}), json!({"factors": [2, 3, 0.5]})] {
            let (mut s, _) = plate_and_post((true, 30.0), (true, 100.0));
            let mut scale = about.clone();
            scale["bodies"] = json!(["Post", "Pin"]);
            scale.as_object_mut().unwrap().extend(factor.as_object().unwrap().clone());
            run(&mut s, "solid.scale", scale);
            let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            let kind = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Scale1").unwrap();
            let own = kind.as_object_mut().unwrap().remove("placed");
            let picked = kind.get_mut("about").and_then(Value::as_object_mut).and_then(|a| a.remove("placed"));
            assert!(own.is_some() || picked.is_some(), "{about}: no mark in {kind}");
            let older = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
            for body in ["Post", "Pin"] {
                assert_eq!(world_bbox(&s, body), world_bbox(&older, body), "{about}, {factor}, {body}");
            }
        }
    }
}

/// `scale-of-bodies-of-two-parts-0.72.0.sc`: three plates in the root, each scaled by 2 with a post
/// of a part moved 100 along x, about no point, the centre and (160, 0, 0). 0.72.0 scaled each body
/// by the same numbers in its own part (b = 0, 35 and 160 in both). The design opens and rebuilds as
/// it was saved (#40872), and stays so when a Scale is edited or redefined with the same point and
/// bodies: tripled, x goes to 3x - 2b in each part. A point picked anew is as in a new Scale.
#[test]
fn scales_of_bodies_of_two_parts_saved_by_0_72_0_open_as_they_were_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/scale-of-bodies-of-two-parts-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    s.refresh();
    let along = |s: &Session, wanted: [[f64; 4]; 3], what: &str| {
        for (i, [plate, plate_end, post, post_end]) in (1..).zip(wanted) {
            for (body, low, high) in [("Plate", plate, plate_end), ("Post", post, post_end)] {
                let got = world_bbox(s, &format!("{body} {i}"));
                assert!((got.0.x - low).abs() < 1e-6 && (got.1.x - high).abs() < 1e-6, "{what}, {body} {i}: {got:?}, want x {low} to {high}");
            }
        }
    };
    let saved = [[0.0, 80.0, 220.0, 240.0], [-35.0, 45.0, 185.0, 205.0], [-160.0, -80.0, 60.0, 80.0]];
    along(&s, saved, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    along(&s, saved, "computed again");
    along(&reopened(&s), saved, "saved and opened again");
    let tripled = [[0.0, 120.0, 280.0, 310.0], [-70.0, 50.0, 210.0, 240.0], [-320.0, -200.0, -40.0, -10.0]];
    let mut edited = reopened(&s);
    let mut redefined = reopened(&s);
    for i in 1..=3 {
        run(&mut edited, "timeline.edit", json!({"feature": format!("Scale{i}"), "set": {"factor": "3"}}));
        let mut params = json!({"bodies": [format!("Plate {i}"), format!("Post {i}")], "factor": 3});
        match i {
            2 => params["about"] = json!("centre"),
            3 => params["origin"] = json!([160, 0, 0]),
            _ => {}
        }
        run(&mut redefined, "timeline.redefine", json!({"feature": format!("Scale{i}"), "command": "solid.scale", "params": params}));
    }
    along(&edited, tripled, "edited");
    along(&redefined, tripled, "redefined");
    // About (0, 0, 0), (160, 0, 0) and the centre at 85: 3x, 3x - 320 and 3x - 170 for all of them.
    let anew = [json!({"about": {"type": "origin"}}), json!({"origin": [160, 0, 0]}), json!({"about": "centre"})];
    for (i, mut params) in (1..).zip(anew) {
        params["bodies"] = json!([format!("Plate {i}"), format!("Post {i}")]);
        params["factor"] = json!(3);
        run(&mut redefined, "timeline.redefine", json!({"feature": format!("Scale{i}"), "command": "solid.scale", "params": params}));
    }
    along(&redefined, [[0.0, 120.0, 480.0, 510.0], [-320.0, -200.0, 160.0, 190.0], [-170.0, -50.0, 310.0, 340.0]], "a point picked anew");
}

/// Replace Face puts a face onto the plane of a face of another part where that part is shown
/// (#40625), whichever part is placed how and whichever is active: read in the target's own part,
/// the plate's end at x = 40 went to 60, not to the post's face at 160.
#[test]
fn replace_face_goes_to_a_face_of_another_part_where_it_is_shown() {
    let replace = |s: &mut Session, face: Value, target: [f64; 3]| {
        run(s, "solid.replace_face", json!({"faces": [face], "target_face": target}));
    };
    // The body named, as an edit of the feature names it, is the faces' and not the target's.
    let (mut s, _) = plate_and_post((false, 0.0), (false, 100.0));
    run(&mut s, "solid.replace_face", json!({"faces": [[40, 15, 5]], "target_face": [160, 5, 10], "body": "Plate"}));
    plate_fills(&s, [0.0; 3], [160.0, 30.0, 10.0], "the body named");
    for active in ["root", "PartPlate", "PartPost"] {
        // The plate's end onto the post's near side, at 60 + 100.
        let (mut s, _) = plate_and_post((false, 0.0), (false, 100.0));
        run(&mut s, "component.activate", json!({"component": active}));
        replace(&mut s, json!([40, 15, 5]), [160.0, 5.0, 10.0]);
        plate_fills(&s, [0.0; 3], [160.0, 30.0, 10.0], active);
        run(&mut s, "edit.undo", json!({}));
        plate_fills(&s, [0.0; 3], [40.0, 30.0, 10.0], active);
        run(&mut s, "edit.redo", json!({}));
        let opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        plate_fills(&opened, [0.0; 3], [160.0, 30.0, 10.0], active);
        // Turned a quarter turn, that side faces along y, at 60: the plate's side at y = 30 goes there.
        let (mut s, _) = plate_and_post((false, 0.0), (true, 100.0));
        run(&mut s, "component.activate", json!({"component": active}));
        replace(&mut s, json!([20, 30, 5]), [95.0, 60.0, 10.0]);
        plate_fills(&s, [0.0; 3], [40.0, 60.0, 10.0], active);
        // The plate moved and not the post: from 10 to 50, its end goes to 60.
        let (mut s, _) = plate_and_post((false, 10.0), (false, 0.0));
        run(&mut s, "component.activate", json!({"component": active}));
        replace(&mut s, json!([50, 15, 5]), [60.0, 5.0, 10.0]);
        plate_fills(&s, [10.0, 0.0, 0.0], [60.0, 30.0, 10.0], active);
    }
    // The face given by its name.
    let (mut s, _) = plate_and_post((false, 10.0), (false, 100.0));
    let end = |s: &mut Session| {
        let faces = run(s, "model.faces", json!({"body": "Plate"}))["faces"].clone();
        faces.as_array().unwrap().iter().find(|f| f["plane_normal"][0].as_f64().is_some_and(|x| x > 0.5)).unwrap()["name"].clone()
    };
    let name = end(&mut s);
    assert!(name.is_string());
    replace(&mut s, name, [160.0, 5.0, 10.0]);
    plate_fills(&s, [10.0, 0.0, 0.0], [160.0, 30.0, 10.0], "by name");
    // And with the part inside another and placed once more, 300 further in the root, where that copy
    // comes first: the face named is that of the first placement, which goes from 10 to 160.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Group", "grounded": false}));
    run(&mut s, "component.create", json!({"name": "PartPlate", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "PartPlate:1", "translate": [10, 0, 0], "capture": true}));
    run(&mut s, "occurrence.copy", json!({"component": "PartPlate", "parent": "root", "translate": [300, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [160, 0, 0], "operation": "new", "body_name": "Post"}));
    let frames = s.body_frames();
    let plates: Vec<_> = frames.iter().filter(|(_, own, _)| own == "Plate").map(|(world, _, m)| (world.as_str(), m[3][0])).collect();
    assert_eq!(plates, [("Plate (PartPlate:2)", 310.0), ("Plate", 10.0)]);
    let name = end(&mut s);
    replace(&mut s, name, [160.0, 5.0, 10.0]);
    plate_fills(&s, [10.0, 0.0, 0.0], [160.0, 30.0, 10.0], "by name, placed twice");
}

/// Two picks can be one point in their own frames. The frame of the pick there is that of the first one
/// on a body: a pick in the air before it does not hide it. Asked for by the parameter, it is the
/// pick's given for that one, and none for the pick in the air.
#[test]
fn a_pick_in_the_air_does_not_hide_the_frame_of_one_on_a_body_at_the_same_point() {
    let p = Vec3::new(15.0, 10.0, 10.0);
    let mut moved = solidcraft_doc::IDENTITY;
    moved[3][0] = 50.0;
    super::PICKS.with(|picks| picks.borrow_mut().clear());
    super::remember("position", p, p, Vec::new(), solidcraft_doc::IDENTITY);
    assert_eq!(super::picked_frame(p), None);
    super::remember("extent", p, Vec3::new(65.0, 10.0, 10.0), vec!["Body1".into()], moved);
    assert_eq!(super::picked_frame(p), Some(moved));
    assert_eq!((super::picked_for("position", p), super::picked_for("extent", p)), (None, Some((vec!["Body1".into()], moved))));
}

/// Two parts made alike, the twin moved 100 along x: a face or a corner of the one and the same of
/// the other are at one point of their own parts. The plate's end goes from 40 to the twin's at 140,
/// and doubled about the twin's corner (100, 0, 0) the plate runs from -100 to -20.
#[test]
fn a_face_or_a_corner_of_a_part_made_alike_is_the_one_picked() {
    let twins = || {
        let mut s = Session::default();
        for body in ["Plate", "Twin"] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": format!("Part{body}"), "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "operation": "new", "body_name": body}));
        }
        run(&mut s, "occurrence.move", json!({"occurrence": "PartTwin:1", "translate": [100, 0, 0], "capture": true}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        s
    };
    let mut s = twins();
    run(&mut s, "solid.replace_face", json!({"faces": [[40, 15, 5]], "target_face": [140, 15, 5]}));
    plate_fills(&s, [0.0; 3], [140.0, 30.0, 10.0], "the twin's end");
    // The target is its own pick, whatever else the faces are given with: `at` lies on a third plate
    // whose end is that same point of its part, at 160. The end goes to the twin's, at 60.
    let mut s = twins();
    run(&mut s, "occurrence.move", json!({"occurrence": "PartTwin:1", "translate": [-80, 40, 0], "capture": true}));
    run(&mut s, "component.create", json!({"name": "PartThird", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Third"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "PartThird:1", "translate": [120, 40, 0], "capture": true}));
    let face = json!({"point": [40, 15, 5], "at": [160, 55, 5]});
    run(&mut s, "solid.replace_face", json!({"faces": [face], "target_face": [60, 55, 5]}));
    plate_fills(&s, [0.0; 3], [60.0, 30.0, 10.0], "the twin's end, not the third's");
    let mut s = twins();
    run(&mut s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "about": {"vertex": [100, 0, 0]}}));
    plate_fills(&s, [-100.0, 0.0, 0.0], [-20.0, 60.0, 20.0], "the twin's corner");
}

/// An extrude up to a point on another body, and a revolve up to one, in a part moved and turned
/// in the assembly, with the part, the root or another component active, the moves captured or
/// left pending: the point is picked where the target is shown, and the extent is as it is in the
/// part left where it was. With the root or another component active and the moves pending, the
/// point was read where the design has the part, not where it is shown: the 10 x 10 foot ran 29.6
/// instead of 25 and the quarter turn came out another size, with no word.
#[test]
fn extrude_and_revolve_up_to_a_point_find_the_target_where_it_is_shown() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 20, "height": 2, "corner": [0, 0, 25], "operation": "new", "body_name": "Ceiling"}));
        run(s, "solid.box", json!({"length": 4, "width": 20, "height": 20, "corner": [-2, 2, -5], "operation": "new", "body_name": "Target"}));
        run(s, "solid.box", json!({"length": 1, "width": 1, "height": 20, "corner": [0, 0, -5], "operation": "new", "body_name": "Pole"}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
        run(s, "sketch.finish", json!({}));
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
        run(s, "sketch.finish", json!({}));
    };
    let quarter = std::f64::consts::PI * (10.0 * 10.0 - 5.0 * 5.0) * 5.0 / 4.0;
    for placing in PLACINGS {
        let (mut s, frame) = turned_part(build, true, placing);
        run(&mut s, "solid.extrude", json!({"sketch": "Foot", "to": shown(&frame, 10.0, 10.0, 25.0), "operation": "new", "body_name": "Rod"}));
        let got = body_volume(&s, "Rod");
        assert!((got - 2500.0).abs() < 1e-3, "{placing:?}: the foot ran to {got}, want 2500");
        let axis = json!({"edge": shown(&frame, 0.0, 0.0, 2.5)});
        run(
            &mut s,
            "solid.revolve",
            json!({"sketch": "Ring", "axis": axis, "to": shown(&frame, 0.0, 12.0, 15.0), "operation": "new", "body_name": "Turn"}),
        );
        let got = body_volume(&s, "Turn");
        assert!((got - quarter).abs() < 1e-3 * quarter, "{placing:?}: the ring turned to {got}, want {quarter}");
    }
}

/// A face extruded up to a point on a part whose move is not captured: the extrude captures the
/// position of the face's own part first, and a point on that part stays where it is shown. A
/// point on another part whose move stays pending is read where the design has that part, as a
/// sketch profile reads it. A 10 x 10 face run 15 mm up to the ceiling holds 1500 mm3.
#[test]
fn a_face_extruded_up_to_a_point_on_a_moved_part_ends_where_it_is_shown() {
    let source = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Source"}));
    };
    let ceiling = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 30, "width": 30, "height": 2, "corner": [-10, -10, 25], "operation": "new", "body_name": "Ceiling"}));
    };
    let extrude = |s: &mut Session, face_frame: &solidcraft_doc::Mat, to_frame: &solidcraft_doc::Mat, placing: (Active, bool), what: &str| {
        let p = json!({
            "face": shown(face_frame, 5.0, 5.0, 10.0),
            "face_body": "Source",
            "to": shown(to_frame, 5.0, 5.0, 25.0),
            "operation": "new",
            "body_name": "Rod"
        });
        run(s, "solid.extrude", p);
        let got = body_volume(s, "Rod");
        assert!((got - 1500.0).abs() < 1e-3, "{placing:?} {what}: the face ran to {got}, want 1500");
    };
    for placing in PLACINGS {
        let both = |s: &mut Session| {
            source(s);
            ceiling(s);
        };
        let (mut s, frame) = turned_part(both, true, placing);
        extrude(&mut s, &frame, &frame, placing, "ceiling in the face's part");
    }
    // The ceiling in its own part, moved +100 and not captured, while the face's part is not
    // moved: the point is read where the design has the lid (z 25), not where it is shown
    // (z 125), so the rod is 15 mm high, not 115 mm.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    source(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Lid", "grounded": false}));
    ceiling(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Lid:1", "translate": [0, 0, 100], "capture": false}));
    let lid_frame = s.active_component_frame();
    run(&mut s, "component.activate", json!({"component": "root"}));
    extrude(&mut s, &solidcraft_doc::IDENTITY, &lid_frame, (Active::Root, false), "ceiling in a moved lid part");
}

/// A pipe and a sweep along an edge of a block in a part moved and turned in the assembly, with
/// the part, the root or another component active, the moves captured or left pending: the edge
/// is picked where the part is shown. With the root or another component active and the moves
/// pending, it was looked for where the design has the part, and both were refused ("no edge
/// near a picked point"). A 4 mm tube along the block's 40 mm edge holds pi * 2^2 * 40 mm3. The
/// point is given as `[x, y, z]` and as `{x, y, z}`.
///
/// The tube is a body of the active component, built where the design has the block's edge. It
/// lies on the edge as shown, except with the root or another component active and the moves
/// pending: then it lies on the edge once the move is reverted, as a construction picked there does.
#[test]
fn a_pipe_and_a_sweep_along_a_body_edge_find_it_where_the_part_is_shown() {
    let build = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(s, "sketch.create", json!({"plane": "YZ", "name": "Prof"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
        run(s, "sketch.finish", json!({}));
    };
    let want = std::f64::consts::PI * 4.0 * 40.0;
    for placing in PLACINGS {
        for object in [false, true] {
            let (mut s, frame) = turned_part(build, true, placing);
            let at = shown(&frame, 20.0, 0.0, 0.0);
            let at = if object { json!({"x": at[0], "y": at[1], "z": at[2]}) } else { at };
            let edge = json!({"path_body": "Block", "path_edges": [at], "operation": "new"});
            let mut pipe = edge.clone();
            pipe["diameter"] = json!(4);
            pipe["body_name"] = json!("Tube");
            run(&mut s, "solid.pipe", pipe);
            let mut sweep = edge;
            sweep["sketch"] = json!("Prof");
            sweep["body_name"] = json!("Rail");
            run(&mut s, "solid.sweep", sweep);
            for body in ["Tube", "Rail"] {
                let got = body_volume(&s, body);
                assert!((got - want).abs() < 1e-3 * want, "{placing:?}: {body} holds {got}, want {want}");
            }
            let (active, captured) = placing;
            let designed = Vec3::new(20.0, 0.0, 0.0);
            let shown_middle = solidcraft_doc::apply_point(&frame, designed);
            let lies_about = |s: &Session, about: Vec3| {
                for body in ["Tube", "Rail"] {
                    let (lo, hi) = world_bbox(s, body);
                    let middle = (lo + hi) * 0.5;
                    assert!(middle.dist(about) < 0.1, "{placing:?}: {body} lies about {middle:?}, want {about:?}");
                }
            };
            lies_about(&s, if captured || matches!(active, Active::Part) { shown_middle } else { designed });
            if !captured {
                run(&mut s, "component.revert_position", json!({}));
                lies_about(&s, designed);
            }
        }
    }
}

/// Which body a point lies on is measured on the exact faces: a box 20 on a side has the diagonal
/// 20√3 ≈ 34.64, so a point up to a thousandth of that, 0.0346, off its top is on it, and 0.04 is
/// not; a point on a cylinder's wall is 0 from it, where the display mesh's chords lie inside.
#[test]
fn the_body_under_a_point_is_measured_on_its_exact_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "operation": "new", "body_name": "Cube"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "axis": [0, 0, 1], "radius": 7, "height": 10, "operation": "new", "body_name": "Rod"}));
    let st = s.model.state();
    let cube = st.body("Cube").unwrap();
    assert_eq!(super::body_distance(cube, Vec3::new(10.0, 10.0, 20.0)), Some(0.0));
    let d = super::body_distance(cube, Vec3::new(10.0, 10.0, 20.03)).unwrap();
    assert!((d - 0.03).abs() < 1e-9, "{d}");
    assert_eq!(super::body_distance(cube, Vec3::new(10.0, 10.0, 20.04)), None);
    assert_eq!(super::body_distance(cube, Vec3::new(f64::NAN, 10.0, 20.0)), None);
    let rod = st.body("Rod").unwrap();
    // 7 along the 30° direction from the axis: on the wall, between the mesh's vertices.
    let (c, sn) = (3.0_f64.sqrt() / 2.0, 0.5);
    let d = super::body_distance(rod, Vec3::new(50.0 + 7.0 * c, 7.0 * sn, 5.0)).unwrap();
    assert!(d < 1e-9, "{d}");
    assert_eq!(super::body_distance(rod, Vec3::new(10.0, 10.0, 20.0)), None, "the cube's top is off the rod");
}

#[test]
fn every_body_key_of_the_frames_table_is_looked_up_without_its_spaces() {
    use crate::frames::{BODY_NAME_KEYS, K, table};
    for spec in crate::cmd::command_specs() {
        for (key, kind) in table(spec.id) {
            assert!(!matches!(kind, K::Body) || BODY_NAME_KEYS.contains(key), "{}: `{key}` names bodies", spec.id);
        }
    }
}

/// #34092: a turned barrel's side, an arc of radius 50 whose centre lies 30 past the axis, is read
/// as a torus with a negative ring radius (a lemon) where before it had no analytic surface. A
/// construction axis through it or a point at its centre is still refused, as it was then.
#[test]
fn a_barrels_side_gives_no_construction_axis_or_centre_as_before_it_was_a_torus() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [17.69696, -15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [17.69696, -15], "through": [20, 0], "end": [17.69696, 15]}));
    run(&mut s, "sketch.line", json!({"points": [[17.69696, 15], [0, 15], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Barrel"}));
    let axis = s.execute("construct.axis.through_cylinder", &json!({"face": {"face": [20, 0, 0]}, "name": "Spin"}));
    assert!(axis.is_err(), "{axis:?}");
    let centre = s.execute("construct.point.center", &json!({"of": {"face": [20, 0, 0]}, "name": "Middle"}));
    assert!(centre.is_err(), "{centre:?}");
    eprintln!("barrel side: axis {:?}; centre {:?}", axis.err().map(|e| e.to_string()), centre.err().map(|e| e.to_string()));
}

/// A pattern in the root whose source stands in a moved component, ending To Object on the
/// plate's far edge: the copies are spaced from where the source is shown, as they are with the
/// component left where it was made (#40322). Plate 80 x 40 x 10 with a boss at (15, 20); the
/// three copies lie 15, 47.5 and 80 along the plate, so the boss count and place are those.
#[test]
fn a_to_object_pattern_measures_a_moved_source_where_it_is_shown() {
    for shift in [0.0, 100.0] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "P", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"base": [15, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "P:1", "translate": [shift, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let v0 = body_volume(&s, "Plate");
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["C"], "dir1": [1, 0, 0], "count1": 3, "name": "Pat", "reference1": {"edge": [80.0 + shift, 20, 10]}}),
        );
        // The last copy ends at x = 80 along the plate: half of its boss stands over the edge.
        let (_, max) = world_bbox(&s, "Plate");
        assert!((max.x - (82.0 + shift)).abs() < 1e-2, "shift {shift}: {max:?}");
        assert!(body_volume(&s, "Plate") > v0, "shift {shift}");
    }
}

/// The same with a hole as the source, and with the component turned after the body was moved
/// inside it: each is measured where it is shown (#40322).
#[test]
fn a_to_object_pattern_measures_a_hole_and_a_turned_source_where_they_are_shown() {
    let part = |s: &mut Session| {
        run(s, "component.create", json!({"name": "P", "grounded": false}));
        run(s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    };
    let bore = std::f64::consts::PI * 2.0 * 2.0 * 5.0;

    // Holes at x = 115, 147.5 and 180: the last is half over the plate's end.
    let mut s = Session::default();
    part(&mut s);
    run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "diameter": 4, "depth": 5, "name": "C"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "P:1", "translate": [100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let v0 = body_volume(&s, "Plate");
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["C"], "dir1": [1, 0, 0], "count1": 3, "name": "Pat", "reference1": {"edge": [180, 20, 10]}}),
    );
    let cut = v0 - body_volume(&s, "Plate");
    assert!((cut - 1.5 * bore).abs() < 1e-3, "cut {cut}, want {}", 1.5 * bore);

    // The boss is shown at y = 25 and the edge at y = 90, so the last copy ends at y = 92.
    let mut s = Session::default();
    part(&mut s);
    run(&mut s, "solid.cylinder", json!({"base": [15, 20, 10], "axis": [0, 0, 1], "radius": 2, "height": 5, "operation": "join", "name": "C"}));
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [10, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "P:1", "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["C"], "dir1": [0, 1, 0], "count1": 3, "name": "Pat", "reference1": {"edge": [-20, 90, 10]}}),
    );
    let (_, max) = world_bbox(&s, "Plate");
    assert!((max.y - 92.0).abs() < 1e-2, "{max:?}");
}
