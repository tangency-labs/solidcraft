//! Components as frames (regression cases for user bug #4): picks, sketches and bodies on
//! moved components and pasted instances.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcraft_derive::json;

use super::{rel, run};
use crate::*;

/// Components are frames: world picks on a moved component (whichever is active) land on its
/// geometry, bodies moved into it keep their place, and sketches on its faces follow it.
#[test]
fn moved_component_picks_and_frames() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let (cid, occ) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 4, "height": 4, "body_name": "ArmBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 50, 0]}));
    let wbox = |s: &Session, b: &str| s.world_state().unwrap().body(b).unwrap().mesh().bounds();
    let vol = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["total"]["volume_mm3"].as_f64().unwrap();
    // Root active: a fillet picked at the moved edge in the world.
    run(&mut s, "solid.fillet", json!({"edges": [[25, 54, 4]], "radius": 1}));
    assert!(rel(vol(&mut s, "ArmBody"), 160.0 - (1.0 - PI / 4.0) * 10.0) < 1e-4, "{}", vol(&mut s, "ArmBody"));
    // An explicit fixed plane on the modified body's top keeps the world pick;
    // unsupported modifier lineage cannot silently create a weak attachment.
    let sk = run(&mut s, "sketch.create", json!({"plane": {"face": [25, 52, 4],"fixed":true}}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({"sketch": sk["sketch"]}));
    let z: Vec<f64> = si["points"].as_array().unwrap().iter().map(|p| p["world"][2].as_f64().unwrap()).collect();
    assert!(z.iter().all(|z| (z - 4.0).abs() < 1e-6), "{si}");
    // Base moved into the moved component stays where it was.
    let before = wbox(&s, "Base");
    run(&mut s, "component.move_bodies", json!({"bodies": ["Base"], "component": "Arm"}));
    let after = wbox(&s, "Base");
    assert!(before.min.dist(after.min) < 1e-9 && before.max.dist(after.max) < 1e-9, "{before:?} {after:?}");
    // A pasted instance: a pick on it lands on the shared definition.
    run(&mut s, "occurrence.copy", json!({"component": cid, "translate": [0, 20, 0]}));
    let v0 = vol(&mut s, "ArmBody");
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let inst = names.iter().find(|n| n.starts_with("ArmBody (")).cloned().unwrap();
    let ib = wbox(&s, &inst);
    // Its bottom edge along x at the far side (y max, z 0).
    run(&mut s, "solid.fillet", json!({"edges": [[25, ib.max.y, 0]], "radius": 1}));
    assert!(vol(&mut s, "ArmBody") < v0 - 1.0, "the instance's pick reached the definition");
}

/// An extrude in a moved component, made from a sketch of another component (here the root), is
/// built where the sketch is shown: the sketch is seen through both placements, as a sketch on
/// that component's face already is. Before, its plane was read as if it were in the feature's
/// own component, so the join landed turned along with the moved component.
#[test]
fn extrude_in_a_moved_component_from_a_root_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-40, -5], "p1": [0, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Jaw"}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Jaw"]}));
    let jaw = made["components"][0]["component"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": "Jaw:1", "grounded": false}));
    // Turned half a turn about Z: the jaw now lies along +X (x 0..40, y -5..5).
    run(&mut s, "occurrence.move", json!({"occurrence": "Jaw:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    // A root sketch: a tab on the jaw's +Y side, x 30..40, y 5..7 in the world.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 5], "p1": [40, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": jaw}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 10, "operation": "join", "targets": ["Jaw"]}));
    let b = s.world_state().unwrap().body("Jaw").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-6;
    assert!(near(b.min.x, 0.0) && near(b.max.x, 40.0) && near(b.min.y, -5.0) && near(b.max.y, 7.0), "{b:?}");
    let v = run(&mut s, "inspect.measure", json!({"bodies": ["Jaw"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v, 4000.0 + 200.0) < 1e-6, "{v}");
}

/// A loft in a moved component through a section of another component (#26197): that section
/// stays where its own component shows it, and only the loft's own section moves with the loft's
/// component.
#[test]
fn loft_in_a_moved_component_keeps_a_section_of_another_component_in_place() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "A", "parent": "root", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Circ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "B", "parent": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 100, "name": "Rect"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [30, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B", "translate": [-25, 10, 0]}));
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Rect"}, {"sketch": "Circ"}], "body_name": "Duct"}));
    let b = s.world_state().unwrap().body("Duct").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-6;
    assert!(near(b.min.x, 0.0) && near(b.max.x, 75.0), "the circle stays at x 0, the rectangle moves to x 75: {b:?}");
    // Moving A afterwards takes its section along.
    run(&mut s, "occurrence.move", json!({"occurrence": "A", "translate": [0, 0, 10]}));
    let b = s.world_state().unwrap().body("Duct").unwrap().mesh().bounds();
    assert!(near(b.min.x, 0.0) && near(b.max.x, 75.0) && near(b.max.z, 30.0), "the circle follows A up: {b:?}");

    // A loft to a point of another component: the apex is where that component shows it.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "A", "parent": "root", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "B", "parent": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B", "translate": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Base"}, {"sketch": "Top", "point": "apex"}], "body_name": "Spire"}));
    let b = s.world_state().unwrap().body("Spire").unwrap().mesh().bounds();
    assert!(near(b.min.x, 0.0) && near(b.max.x, 50.0) && near(b.max.z, 30.0), "the apex stays at the origin: {b:?}");
    run(&mut s, "occurrence.move", json!({"occurrence": "A", "translate": [0, 0, 10]}));
    let b = s.world_state().unwrap().body("Spire").unwrap().mesh().bounds();
    assert!(near(b.max.z, 40.0), "the apex follows A up: {b:?}");
}

/// To Object in a moved component: the picked face is a world point, kept in the feature's own
/// component like its other picks, so the extrude ends at that face (here the jaw's top, 10 mm
/// above the sketch) wherever the component is placed.
#[test]
fn extrude_to_a_face_in_a_moved_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-40, -5], "p1": [0, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Jaw"}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Jaw"]}));
    let jaw = made["components"][0]["component"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": "Jaw:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Jaw:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0]}));
    // Lifted too, so the jaw's own frame and the world differ in height (x 0..40, z 5..15).
    run(&mut s, "occurrence.move", json!({"occurrence": "Jaw:1", "translate": [0, 0, 5]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 5], "p1": [40, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": jaw}));
    // Up to the jaw's top face, picked in the world at its middle: the tab rises from z 0 to 15.
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "to": [20, 0, 15], "operation": "join", "targets": ["Jaw"]}));
    let b = s.world_state().unwrap().body("Jaw").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-6;
    assert!(
        near(b.min.x, 0.0) && near(b.max.x, 40.0) && near(b.min.y, -5.0) && near(b.max.y, 7.0) && near(b.min.z, 0.0) && near(b.max.z, 15.0),
        "{b:?}"
    );
    let v = run(&mut s, "inspect.measure", json!({"bodies": ["Jaw"]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(v, 4000.0 + 10.0 * 2.0 * 15.0) < 1e-6, "{v}");
}

/// Component `Target` with a ramp (top face z = -20 + y/2 over x -10..10, y -20..20, in its own
/// frame), its occurrence moved by `moves`, then a new component `Post`, active, with a 6 x 6 mm
/// sketch `Pad` centred at the origin (#928).
fn ramp_and_pad(s: &mut Session, moves: &[serde_json::Value]) {
    run(s, "component.create", json!({"name": "Target", "grounded": false}));
    run(s, "sketch.create", json!({"plane": "YZ", "name": "Wedge"}));
    run(s, "sketch.line", json!({"points": [[-20, -30], [20, -30], [20, -10], [-20, -30]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Wedge", "distance": "20 mm", "direction": "symmetric", "body_name": "Ramp"}));
    run(s, "component.activate", json!({"component": "root"}));
    for m in moves {
        run(s, "occurrence.move", m.clone());
    }
    run(s, "component.create", json!({"name": "Post"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Pad"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-3, -3], "p1": [3, 3]}));
    run(s, "sketch.finish", json!({}));
}

fn leg_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({"bodies": ["Leg"]}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// To Object on a slanted face of a body in another component whose occurrence is moved: the
/// extrude ends at the face where it is shown, not where the component's own frame has it
/// (#928: the pad ran 20 mm deep, as if the ramp had not moved).
#[test]
fn extrude_to_a_slanted_face_in_another_moved_component() {
    // Moved 5 mm along +y: the face is z = -20 + (y - 5)/2, 22.5 mm below the pad on average.
    let mut s = Session::default();
    ramp_and_pad(&mut s, &[json!({"occurrence": "Target:1", "space": "world", "translate": [0, 5, 0]})]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Pad", "distance": "1 mm", "direction": "negative", "to": [0, 5, -20], "operation": "new", "body_name": "Leg"}),
    );
    let v = leg_volume(&mut s);
    assert!(rel(v, 36.0 * 22.5) < 1e-6, "{v}");
    // Turned a quarter turn about Z and moved 4 mm along +x: the face is z = -18 - x/2.
    let mut s = Session::default();
    ramp_and_pad(
        &mut s,
        &[json!({"occurrence": "Target:1", "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0], "translate": [4, 0, 0]})],
    );
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Pad", "distance": "1 mm", "direction": "negative", "to": [0, 0, -18], "operation": "new", "body_name": "Leg"}),
    );
    let v = leg_volume(&mut s);
    assert!(rel(v, 36.0 * 18.0) < 1e-6, "{v}");
}

/// From Object on a slanted face in another, moved component: the extrude starts on the face as
/// shown, z = -20 + (y - 5)/2, so from z -21 at y 3 to -24 at y -3 and 4 mm on, down to -28; not
/// on the face in the component's frame, which would start it at z -18.5 (#17639).
#[test]
fn extrude_from_a_slanted_face_in_another_moved_component() {
    let mut s = Session::default();
    ramp_and_pad(&mut s, &[json!({"occurrence": "Target:1", "space": "world", "translate": [0, 5, 0]})]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Pad", "from": [0, 5, -20], "distance": 4, "direction": "negative", "operation": "new", "body_name": "Leg"}),
    );
    let b = s.world_state().unwrap().body("Leg").unwrap().mesh().bounds();
    assert!((b.max.z + 21.0).abs() < 1e-6 && (b.min.z + 28.0).abs() < 1e-6, "{b:?}");
    let v = leg_volume(&mut s);
    assert!(rel(v, 36.0 * 4.0) < 1e-6, "{v}");
}

/// The To face in another component is kept by name, as one in the same component is: when that
/// component's occurrence moves on, the extrude follows the face.
#[test]
fn extrude_to_a_face_in_another_component_follows_it() {
    let mut s = Session::default();
    ramp_and_pad(&mut s, &[json!({"occurrence": "Target:1", "space": "world", "translate": [0, 5, 0]})]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Pad", "distance": "1 mm", "direction": "negative", "to": [0, 5, -20], "operation": "new", "body_name": "Leg"}),
    );
    let names = s.doc.features.last().map(|f| f.face_names.clone()).unwrap_or_default();
    assert!(names.first().is_some_and(|n| !n.is_empty()), "the To face is stored by name: {names:?}");
    // Another 10 mm along +y: the face is z = -20 + (y - 15)/2, 27.5 mm below the pad on average.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Target:1", "space": "world", "translate": [0, 10, 0]}));
    let v = leg_volume(&mut s);
    assert!(rel(v, 36.0 * 27.5) < 1e-6, "{v}");
}

/// Revolve To a curved face of a body in another component whose occurrence is turned: the
/// sweep is cut back to the post where it is shown (here a quarter of a turn earlier, at 45°).
#[test]
fn revolve_to_a_cylinder_in_another_moved_component() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 14, -5], "radius": 4, "height": 15, "body_name": "PostBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // From 90° round to 45° about Z: the post's axis is at (14 sin 45°, 14 cos 45°).
    run(&mut s, "occurrence.move", json!({"occurrence": "Pin:1", "space": "world", "axis": [0, 0, 1], "angle": "-45 deg", "origin": [0, 0, 0]}));
    run(&mut s, "sketch.create", json!({"name": "Profile", "plane": "XZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [15, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let (c, sn) = ((PI / 4.0).det_cos(), (PI / 4.0).det_sin());
    // The post's side nearest the profile: its axis plus 4 mm turned the same way.
    let to = [14.0 * sn + 4.0 * c, 14.0 * c - 4.0 * sn, 2.0];
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Profile", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "to": to, "operation": "new", "body_name": "Arc"}),
    );
    let world = s.world_state().unwrap();
    let arc = &world.body("Arc").unwrap().body;
    let post = &world.body("PostBody").unwrap().body;
    let overlap = solidcraft_kernel::boolean(arc, post, solidcraft_kernel::BoolOp::Intersect).unwrap();
    assert!(overlap.is_none_or(|b| solidcraft_kernel::measure(&b).unwrap().volume < 1e-3), "the arc runs into the post");
    // Past the picked point's angle (29°) on the inner side, where the post leaves room.
    let at = |r: f64, deg: f64| Vec3::new(r * deg.to_radians().det_cos(), r * deg.to_radians().det_sin(), -2.5);
    assert_eq!(arc.classify_point(at(10.2, 35.0)).unwrap(), solidcraft_kernel::PointClass::Inside, "the arc is not cut back to the post's surface");
}

/// A To Object pick is named after the face it is on, the nearest one, even when a face of a
/// body earlier in the model lies within its naming tolerance: here a big shim of another
/// component 0.02 mm under the floor's top face. Naming the shim's face would move the point
/// onto it and end the extrude 0.02 mm too deep.
#[test]
fn extrude_to_names_the_face_it_is_on() {
    for moved in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
        let z = if moved { -40.02 + 10.0 } else { -40.02 };
        run(&mut s, "solid.box", json!({"corner": [-50, -50, z], "length": 100, "width": 100, "height": 20, "body_name": "Shim"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        if moved {
            run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "space": "world", "translate": [0, 0, -10]}));
        }
        run(&mut s, "component.create", json!({"name": "Post"}));
        run(&mut s, "solid.box", json!({"corner": [-10, -10, -30], "length": 20, "width": 20, "height": 10, "body_name": "Floor"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pad"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, -3], "p1": [3, 3]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Pad", "distance": "1 mm", "direction": "negative", "to": [5, 5, -20], "operation": "new", "body_name": "Leg"}),
        );
        let b = s.world_state().unwrap().body("Leg").unwrap().mesh().bounds();
        assert!((b.min.z + 20.0).abs() < 1e-9 && b.max.z.abs() < 1e-9, "moved {moved}: {b:?}");
    }
}

/// A named To face settles which face the extrude ends at: when a part of another component is
/// later placed against the target, its face through the stored point is as near as the named
/// one, and it comes earlier in the model, but the extrude still follows the slanted face.
#[test]
fn extrude_to_a_named_face_keeps_it_when_another_part_touches_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    // A plate whose top face is z = 50, out of the way for now.
    run(&mut s, "solid.box", json!({"corner": [-50, -50, 30], "length": 100, "width": 100, "height": 20, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Post"}));
    // The ramp in the extrude's own component: top face z = -20 + y/2.
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Wedge"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -30], [20, -30], [20, -10], [-20, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": "20 mm", "direction": "symmetric", "body_name": "Ramp"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pad"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, -3], "p1": [3, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Pad", "distance": "1 mm", "direction": "negative", "to": [0, 2, -19], "operation": "new", "body_name": "Leg"}),
    );
    assert!(rel(leg_volume(&mut s), 36.0 * 20.0) < 1e-6, "{}", leg_volume(&mut s));
    // The plate lowered so its top face runs through the To point (z = -19).
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "space": "world", "translate": [0, 0, -69]}));
    let v = leg_volume(&mut s);
    assert!(rel(v, 36.0 * 20.0) < 1e-6, "the extrude ended at the plate: {v}");
}

/// A body built in a component from a sketch of the root keeps the place its component was moved
/// to when the move is captured (#14513): the body belongs to its component, so it moves with it.
#[test]
fn extrude_from_root_sketch_keeps_the_captured_position_of_its_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "A", "activate": false}));
    run(&mut s, "component.create", json!({"name": "B", "activate": false}));
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 10, "body_name": "PartA"}));
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 10, "body_name": "PartB"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [40, 0, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    let b = s.world_state().unwrap().body("PartB").unwrap().mesh().bounds();
    assert!(near(b.min.x, 40.0) && near(b.max.x, 50.0), "PartB must keep the captured position: {b:?}");
    let a = s.world_state().unwrap().body("PartA").unwrap().mesh().bounds();
    assert!(near(a.min.x, 0.0) && near(a.max.x, 10.0), "PartA stays where its component stands: {a:?}");
}

/// A sweep in a component, from a profile and a path of the root, is built where they are shown.
/// When the component is moved and the move is captured, the swept body keeps the place the
/// component was moved to, as an extrude from the same sketch does (#14513).
#[test]
fn sweep_from_root_sketches_keeps_the_captured_position_of_its_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["down"]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "component.create", json!({"name": "Rail", "grounded": false, "activate": true}));
    let occurrence = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.sweep", json!({"sketch": "Profile", "path_sketch": "Path", "path": ["down"], "operation": "new", "body_name": "Tube"}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [40, 0, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    let b = s.world_state().unwrap().body("Tube").unwrap().mesh().bounds();
    assert!(near(b.min.x, 38.0) && near(b.max.x, 42.0), "the swept body must keep the captured position: {b:?}");
}

/// A pipe in a component, along a path of the root, is built where the path is shown. When the
/// component is moved and the move is captured, the pipe moves with it, as a sweep along the same
/// path does (#27764), also after the design is saved and reopened.
#[test]
fn pipe_from_a_root_path_moves_with_its_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["down"]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "component.create", json!({"name": "Rail", "activate": true}));
    let occurrence = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["down"], "diameter": 4, "operation": "new"}));
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    let b = s.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    assert!(near(b.min.x, -2.0) && near(b.max.x, 2.0), "the pipe is built on its path: {b:?}");
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0], "capture": true, "move_grounded": true}));
    let b = s.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    assert!(near(b.min.x, 48.0) && near(b.max.x, 52.0), "the pipe must move with its component: {b:?}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let b = reopened.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    assert!(near(b.min.x, 48.0) && near(b.max.x, 52.0), "the reopened pipe stays with its component: {b:?}");
}

/// A 20 mm cube `Cube` and the plane `Cut` at x = 10, both of the root, and a component `Half`,
/// active, at the root's origin. Gives the component's placement.
fn cube_and_plane_with_a_component_beside_them(s: &mut Session) -> u64 {
    run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Cut"}));
    run(s, "component.create", json!({"name": "Half", "activate": true}))["occurrence"].as_u64().unwrap()
}

/// Moves a placement 50 mm along x and captures the move.
fn capture_50_along_x(s: &mut Session, occurrence: u64) {
    run(s, "occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0], "capture": true, "move_grounded": true}));
}

/// `body` is 10 x 20 x 20 = 4000 mm3 from x = `from`, in `s` and in the design saved and reopened.
fn assert_half_cube(s: &Session, body: &str, from: f64, when: &str) {
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (s, how) in [(s, "live"), (&reopened, "reopened")] {
        let state = s.world_state().unwrap();
        let b = &state.body(body).unwrap().body;
        let volume = solidcraft_kernel::measure(b).unwrap().volume;
        let bounds = b.exact_bounds().unwrap();
        assert!((volume - 4000.0).abs() < 1e-3, "{when}, {how}: {body} must be 4000 mm3, got {volume} in {bounds:?}");
        assert!(
            (bounds.min.x - from).abs() < 1e-6 && (bounds.max.x - from - 10.0).abs() < 1e-6,
            "{when}, {how}: {body} must start at x {from}: {bounds:?}"
        );
    }
}

/// A Boundary Fill in a component, of a cube and a plane of the root: the half of the cube past
/// x = 10. When the component is moved and the move is captured, the fill keeps its volume and
/// moves with the component (#27764), also when it removes the cube, and after reopening.
#[test]
fn boundary_fill_of_root_tools_moves_with_its_component() {
    for remove_tools in [false, true] {
        let mut s = Session::default();
        let half = cube_and_plane_with_a_component_beside_them(&mut s);
        let mut fill = json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "operation": "new", "body_name": "Fill"});
        fill["remove_tools"] = json!(remove_tools);
        let made = run(&mut s, "solid.boundary_fill", fill);
        assert_half_cube(&s, "Fill", 10.0, "as made");
        capture_50_along_x(&mut s, half);
        assert_half_cube(&s, "Fill", 60.0, "after the move");
        // An edit that keeps the tools keeps the place.
        run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": {"remove_tools": !remove_tools}}));
        assert_half_cube(&s, "Fill", 60.0, "after an edit");
    }
}

/// The fill may name its tool by the feature that makes it: it moves with its component all the
/// same, and keeps its place when that feature is moved into the component.
#[test]
fn boundary_fill_of_a_root_tool_feature_moves_with_its_component() {
    let mut s = Session::default();
    let half = cube_and_plane_with_a_component_beside_them(&mut s);
    let cube = s.model.state().body("Cube").unwrap().feature;
    let fill = json!({"tools": [], "tool_features": [cube], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"});
    run(&mut s, "solid.boundary_fill", fill);
    assert_half_cube(&s, "Fill", 10.0, "as made");
    run(&mut s, "component.activate", json!({"component": "root"}));
    capture_50_along_x(&mut s, half);
    assert_half_cube(&s, "Fill", 60.0, "after the move");
    let plane = s.doc.features.iter().find(|f| f.name == "Cut").unwrap().id;
    run(&mut s, "component.move_features", json!({"features": [cube, plane], "component": "Half"}));
    assert_half_cube(&s, "Fill", 60.0, "with its tool's feature in its component");
}

/// The plane that cuts the root's cube may be the fill's own component's: it keeps the place it
/// had on the cube when the fill was made.
#[test]
fn boundary_fill_keeps_its_own_plane_on_a_root_tool() {
    let mut s = Session::default();
    let half = cube_and_plane_with_a_component_beside_them(&mut s);
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Own"}));
    run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Own"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
    assert_half_cube(&s, "Fill", 10.0, "as made");
    capture_50_along_x(&mut s, half);
    assert_half_cube(&s, "Fill", 60.0, "after the move");
}

/// The tool is in a component of its own. A move of either component moves the fill, so moving
/// both moves it twice, as an extrude of another component's sketch does.
#[test]
fn boundary_fill_follows_the_component_of_its_tool_and_its_own() {
    let mut s = Session::default();
    let source = run(&mut s, "component.create", json!({"name": "Source", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 20, "corner": [10, 0, 0], "body_name": "Tool"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let half = run(&mut s, "component.create", json!({"name": "Half", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.boundary_fill", json!({"tools": ["Tool"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    capture_50_along_x(&mut s, source);
    assert_half_cube(&s, "Fill", 60.0, "after the tool's move");
    capture_50_along_x(&mut s, half);
    assert_half_cube(&s, "Fill", 110.0, "after both moves");
}

/// A fill that cuts takes its cell along too: the component's own 20 mm block keeps the cut it
/// had before the component was moved.
#[test]
fn boundary_fill_cut_by_root_tools_stays_on_its_components_body() {
    let mut s = Session::default();
    let half = cube_and_plane_with_a_component_beside_them(&mut s);
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new_body", "body_name": "Block"}));
    run(
        &mut s,
        "solid.boundary_fill",
        json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "operation": "cut", "participants": ["Block"]}),
    );
    assert_half_cube(&s, "Block", 0.0, "as made");
    capture_50_along_x(&mut s, half);
    assert_half_cube(&s, "Block", 50.0, "after the move");
}

/// The fill stays where it is shown when its component goes under another one, when the fill is
/// moved to the root, and when its tool is moved into its component.
#[test]
fn boundary_fill_keeps_its_place_when_components_are_reorganised() {
    let filled = |s: &mut Session| {
        let half = cube_and_plane_with_a_component_beside_them(s);
        let fill = run(s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
        run(s, "component.activate", json!({"component": "root"}));
        capture_50_along_x(s, half);
        assert_half_cube(s, "Fill", 60.0, "before");
        (half, fill["feature"].clone())
    };
    let mut s = Session::default();
    let (half, _) = filled(&mut s);
    let group = run(&mut s, "component.create", json!({"name": "Group", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": group["occurrence"], "translate": [0, 30, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": half, "parent": group["component"]}));
    assert_half_cube(&s, "Fill", 60.0, "under another component");

    let mut s = Session::default();
    let (_, fill) = filled(&mut s);
    run(&mut s, "component.move_features", json!({"features": [fill], "component": "root"}));
    assert_half_cube(&s, "Fill", 60.0, "moved to the root");

    let mut s = Session::default();
    filled(&mut s);
    let tool = s.model.state().body("Cube").unwrap().feature;
    let plane = s.doc.features.iter().find(|f| f.name == "Cut").unwrap().id;
    run(&mut s, "component.move_features", json!({"features": [tool, plane], "component": "Half"}));
    assert_half_cube(&s, "Fill", 60.0, "with its tools in its component");
}

/// An edit of the tools or planes keeps how far the fill went with its component: another plane at
/// the same place, one more tool, or tools of another component do not bring it back.
#[test]
fn boundary_fill_keeps_its_place_when_its_tools_or_planes_are_edited() {
    for redefine in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 100, 0], "operation": "new_body", "body_name": "Apart"}));
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Same"}));
        run(&mut s, "component.create", json!({"name": "Other", "activate": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new_body", "body_name": "Twin"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let half = cube_and_plane_with_a_component_beside_them(&mut s);
        let made = run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
        capture_50_along_x(&mut s, half);
        assert_half_cube(&s, "Fill", 60.0, "before");
        for (what, tools, plane) in [
            ("another plane", json!(["Cube"]), "Same"),
            ("one more tool", json!(["Cube", "Apart"]), "Same"),
            ("a tool of another component", json!(["Twin"]), "Cut"),
        ] {
            let params = json!({"tools": tools, "planes": [plane], "cells": [[15, 10, 10]]});
            if redefine {
                run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.boundary_fill", "params": params}));
            } else {
                let plane = s.doc.features.iter().find(|f| f.name == plane).unwrap().id;
                let set = json!({"tools": params["tools"], "planes": [{"type": "construction", "feature": plane}]});
                run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": set}));
            }
            assert_half_cube(&s, "Fill", 60.0, &format!("with {what}, redefine {redefine}"));
        }
    }
}

/// A plane of the root is read where the root has it also inside a plane at an angle to it.
#[test]
fn boundary_fill_reads_a_root_plane_inside_an_angled_one() {
    let mut s = Session::default();
    let half = cube_and_plane_with_a_component_beside_them(&mut s);
    let made = run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
    let id = made["feature"].as_u64().unwrap();
    if let solidcraft_doc::FeatureKind::BoundaryFill { planes, .. } = &mut s.doc_mut().feature_mut(id).unwrap().kind {
        let base = Box::new(planes[0].clone());
        let angled =
            json!({"type": "at_angle", "base": serde_json::to_value(base).unwrap(), "axis_origin": [10, 0, 0], "axis_dir": [0, 0, 1], "angle": "0"});
        planes[0] = serde_json::from_value(angled).unwrap();
    }
    s.refresh();
    assert_half_cube(&s, "Fill", 10.0, "as made");
    capture_50_along_x(&mut s, half);
    assert_half_cube(&s, "Fill", 60.0, "after the move");
}

/// Once the fill has moved away from its tools, a feature move that would leave only some of them
/// in its component has no place to keep it at: it is refused, and nothing changes. With the
/// component where the fill was made, or with all of them moved, it keeps its place.
#[test]
fn moving_only_some_tools_of_a_moved_boundary_fill_is_refused() {
    let id = |s: &Session, name: &str| s.doc.features.iter().find(|f| f.name == name).unwrap().id;
    let tool = |s: &Session| s.model.state().body("Cube").unwrap().feature;
    // The cube is the root's: it, or the plane, moves to the fill's component.
    for (cube_moves, captured) in [(true, true), (false, true), (true, false), (false, false)] {
        let mut s = Session::default();
        let half = cube_and_plane_with_a_component_beside_them(&mut s);
        // Away from the root's origin before the fill is made.
        capture_50_along_x(&mut s, half);
        run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
        assert_half_cube(&s, "Fill", 10.0, "as made");
        if captured {
            capture_50_along_x(&mut s, half);
        }
        let at = if captured { 60.0 } else { 10.0 };
        let moves = if cube_moves { tool(&s) } else { id(&s, "Cut") };
        let params = json!({"features": [moves], "component": "Half"});
        if captured {
            let before = s.doc.to_json();
            let error = s.execute("component.move_features", &params).unwrap_err().to_string();
            assert!(error.contains("split"), "{error}");
            assert_eq!(before, s.doc.to_json());
        } else {
            run(&mut s, "component.move_features", params);
        }
        assert_half_cube(&s, "Fill", at, &format!("cube {cube_moves}, captured {captured}"));
    }
    // The cube is the fill's own component's, the plane the root's: the fill alone moves to the root.
    for captured in [true, false] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Cut"}));
        let half = run(&mut s, "component.create", json!({"name": "Half", "activate": true}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
        let made = run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
        let params = json!({"features": [made["feature"]], "component": "root"});
        if captured {
            capture_50_along_x(&mut s, half);
            let error = s.execute("component.move_features", &params).unwrap_err().to_string();
            assert!(error.contains("split"), "{error}");
        } else {
            run(&mut s, "component.move_features", params);
        }
        assert_half_cube(&s, "Fill", if captured { 60.0 } else { 10.0 }, &format!("own cube, captured {captured}"));
    }
}

/// An independent copy of a component with such a fill has its own fill, at the same place in the
/// copy as in the original, and takes it along when the copy is moved. The original stays.
#[test]
fn a_copied_component_keeps_its_boundary_fill_of_root_tools() {
    let mut s = Session::default();
    let half = cube_and_plane_with_a_component_beside_them(&mut s);
    run(&mut s, "solid.boundary_fill", json!({"tools": ["Cube"], "planes": ["Cut"], "cells": [[15, 10, 10]], "body_name": "Fill"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    capture_50_along_x(&mut s, half);
    let copied = run(&mut s, "component.paste_new", json!({"component": "Half", "translate": [0, 60, 0]}));
    let component = copied["component"].as_u64().unwrap();
    let copy = s.doc.occurrences.iter().find(|o| o.component == component).unwrap().id;
    let body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == component).unwrap().name.clone();
    assert_ne!(body, "Fill");
    assert_half_cube(&s, "Fill", 60.0, "the original, after the copy");
    assert_half_cube(&s, &body, 60.0, "the copy");
    capture_50_along_x(&mut s, copy);
    assert_half_cube(&s, "Fill", 60.0, "the original, after the copy's move");
    assert_half_cube(&s, &body, 110.0, "the copy, after its move");
}

/// An extrude in a child component from a shared root sketch captures the relative sketch frame
/// at creation time, so joining or moving that component later moves the extruded body rigidly
/// with the component instead of pulling it back to the root sketch's world placement.
#[test]
fn extrude_from_root_sketch_moves_with_component_after_joint() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.rectangle.center", "params": {"center": [0, 0], "corner": [10, 10]}, "dimensions": {"width": "w", "height": "w"}}),
    );
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.create", json!({"name": "Post", "parent": "root", "grounded": true, "activate": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": "500 mm", "operation": "new", "body_name": "PostBody"}));

    run(&mut s, "component.create", json!({"name": "RailX", "parent": "root", "grounded": false, "activate": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": "400 mm", "operation": "new", "body_name": "RailXBody"}));

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "rigid",
            "name": "Corner",
            "a": {"occurrence": "RailX:1", "point": [0, 0, 0], "z": [0, 0, -1]},
            "b": {"occurrence": "Post:1", "point": [0, 0, 10], "z": [1, 0, 0]},
            "offset": "10 mm"
        }),
    );

    let b = s.world_state().unwrap().body("RailXBody").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    assert!(
        near(b.min.x, 10.0) && near(b.max.x, 410.0) && near(b.min.y, -10.0) && near(b.max.y, 10.0) && near(b.min.z, 0.0) && near(b.max.z, 20.0),
        "RailXBody must move with its joint, not snap back to root Profile: {b:?}"
    );

    // Editing the shared root sketch updates both components while RailX stays along +X.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "24 mm"}));
    let b2 = s.world_state().unwrap().body("RailXBody").unwrap().mesh().bounds();
    assert!(
        near(b2.min.x, 10.0)
            && near(b2.max.x, 410.0)
            && near(b2.min.y, -12.0)
            && near(b2.max.y, 12.0)
            && near(b2.min.z, -2.0)
            && near(b2.max.z, 22.0),
        "RailXBody must reflect updated root profile while staying joined along +X: {b2:?}"
    );
}

/// When both the sketch component and the extruding component live under a shared subassembly,
/// moving the subassembly moves the extruded body once (no double transform), moving the
/// extruding component moves its body rigidly, and moving the sketch's component still propagates.
#[test]
fn extrude_from_sibling_sketch_in_subassembly_moves_once_with_parent() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "parent": "root", "grounded": false, "activate": true}));
    let sub_occ = sub["occurrence"].as_u64().unwrap();

    let master = run(&mut s, "component.create", json!({"name": "Master", "parent": "Sub", "grounded": false, "activate": true}));
    let master_occ = master["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    let rail = run(&mut s, "component.create", json!({"name": "Rail", "parent": "Sub", "grounded": false, "activate": true}));
    let rail_occ = rail["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 20, "operation": "new", "body_name": "RailBody"}));

    run(&mut s, "component.activate", json!({"component": 0}));
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;

    // Move Sub by +100 X: RailBody moves once (+100 X, not +200 X).
    run(&mut s, "occurrence.move", json!({"occurrence": sub_occ, "translate": [100, 0, 0]}));
    let b = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(near(b.min.x, 100.0) && near(b.min.y, 0.0) && near(b.min.z, 0.0), "subassembly move must apply once: {b:?}");

    // Move Rail by +50 Y inside Sub: RailBody moves rigidly with Rail.
    run(&mut s, "occurrence.move", json!({"occurrence": rail_occ, "translate": [0, 50, 0]}));
    let b = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(near(b.min.x, 100.0) && near(b.min.y, 50.0) && near(b.min.z, 0.0), "consumer move must carry body: {b:?}");

    // Move Master by +30 Z inside Sub: RailBody follows the source sketch's component.
    run(&mut s, "occurrence.move", json!({"occurrence": master_occ, "translate": [0, 0, 30]}));
    let b = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(near(b.min.x, 100.0) && near(b.min.y, 50.0) && near(b.min.z, 30.0), "sketch owner move must propagate: {b:?}");

    // Round-trip through JSON preserves the exact same placement.
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    let b2 = reopened.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(near(b2.min.x, 100.0) && near(b2.min.y, 50.0) && near(b2.min.z, 30.0), "reopened placement must match: {b2:?}");

    // Reparenting Rail out of the moved Sub into root preserves RailBody's world position.
    run(&mut s, "occurrence.reparent", json!({"occurrence": rail_occ, "parent": "root"}));
    let b3 = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(near(b3.min.x, 100.0) && near(b3.min.y, 50.0) && near(b3.min.z, 30.0), "reparent must preserve world placement: {b3:?}");
}

/// A revolve in a child component using a root sketch and a qualified axis line in that same
/// sketch keeps its axis and profile in the same captured frame when the component moves.
#[test]
fn revolve_from_root_sketch_with_qualified_axis_moves_with_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    let axis_line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true}));
    let line_id = axis_line["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    let part = run(&mut s, "component.create", json!({"name": "Ring", "parent": "root", "grounded": false, "activate": true}));
    let ring_occ = part["occurrence"].as_u64().unwrap();
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Profile", "axis": {"sketch": "Profile", "curve": line_id}, "angle": "360 deg", "operation": "new", "body_name": "RingBody"}),
    );

    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": ring_occ, "translate": [0, 0, 10]}));

    let b = s.world_state().unwrap().body("RingBody").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-3;
    assert!(
        near(b.min.x, -20.0) && near(b.max.x, 20.0) && near(b.min.y, 0.0) && near(b.max.y, 10.0) && near(b.min.z, -10.0) && near(b.max.z, 30.0),
        "RingBody must move +10 in Z with its component: {b:?}"
    );
}

/// Redefining a cross-component extrude keeps its captured `profile_frame` when only parameters
/// change, and updates it when the profile sketch changes to another component's sketch.
#[test]
fn redefine_preserves_profile_frame_on_param_edit_and_updates_on_sketch_change() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "RootProfile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    let sub = run(&mut s, "component.create", json!({"name": "Sub", "parent": "root", "grounded": false, "activate": true}));
    let sub_occ = sub["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": sub_occ, "translate": [100, 0, 0]}));

    run(&mut s, "component.create", json!({"name": "Master", "parent": "Sub", "grounded": false, "activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SubProfile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    let rail = run(&mut s, "component.create", json!({"name": "Rail", "parent": "Sub", "grounded": false, "activate": true}));
    let rail_occ = rail["occurrence"].as_u64().unwrap();
    let ext = run(&mut s, "solid.extrude", json!({"sketch": "SubProfile", "distance": 20, "operation": "new", "body_name": "RailBody"}));
    let ext_id = ext["feature"].as_u64().unwrap();

    // Move Rail by +25 Y, then redefine distance only: body must stay at y = 25..35.
    run(&mut s, "occurrence.move", json!({"occurrence": rail_occ, "translate": [0, 25, 0]}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": ext_id, "command": "solid.extrude", "params": {"sketch": "SubProfile", "distance": 40, "operation": "new"}}),
    );
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    let b1 = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(
        near(b1.min.x, 100.0) && near(b1.min.y, 25.0) && near(b1.max.z, 40.0),
        "param-only redefine must preserve captured profile frame: {b1:?}"
    );

    // Redefine to RootProfile (at world x = 0..10, y = 0..10): profile_frame must update to root-relative.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": ext_id, "command": "solid.extrude", "params": {"sketch": "RootProfile", "distance": 40, "operation": "new"}}),
    );
    let b2 = s.world_state().unwrap().body("RailBody").unwrap().mesh().bounds();
    assert!(
        near(b2.min.x, 0.0) && near(b2.max.x, 10.0) && near(b2.min.y, 0.0) && near(b2.max.y, 10.0),
        "sketch-changing redefine must update profile frame to new LCA: {b2:?}"
    );
}

/// Pasting an extrude that references a root sketch into another child component captures the
/// target component's profile frame so later moves carry the pasted body with it.
#[test]
fn pasted_extrude_from_root_sketch_moves_with_target_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.create", json!({"name": "RailA", "parent": "root", "grounded": false, "activate": true}));
    let ext = run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 20, "operation": "new", "body_name": "RailABody"}));
    let ext_id = ext["feature"].as_u64().unwrap();

    let rail_b = run(&mut s, "component.create", json!({"name": "RailB", "parent": "root", "grounded": false, "activate": true}));
    let rail_b_occ = rail_b["occurrence"].as_u64().unwrap();
    run(&mut s, "timeline.copy", json!({"features": [ext_id]}));
    run(&mut s, "timeline.paste", json!({}));

    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": rail_b_occ, "translate": [60, 0, 0]}));

    let pasted = s.world_state().unwrap().bodies.iter().find(|b| b.name != "RailABody").unwrap().mesh().bounds();
    let near = |a: f64, e: f64| (a - e).abs() < 1e-5;
    assert!(near(pasted.min.x, 60.0) && near(pasted.max.x, 70.0), "pasted body must move with RailB: {pasted:?}");
}

/// A primitive's axis given by letter or as a vector builds the same solid in a turned component (#21098).
#[test]
fn primitive_axis_letter_and_vector_agree_in_turned_component() {
    let cylinder_bounds = |axis: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "A", "grounded": false, "activate": true}));
        run(&mut s, "occurrence.move", json!({"occurrence": "A:1", "to_matrix": [0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]}));
        run(&mut s, "solid.cylinder", json!({"diameter": "20 mm", "height": "50 mm", "base": [10, 0, 0], "axis": axis, "body_name": "Cyl"}));
        s.world_state().unwrap().body("Cyl").unwrap().mesh().bounds()
    };
    let by_letter = cylinder_bounds(json!("Y"));
    let by_vector = cylinder_bounds(json!([0, 1, 0]));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-5;
    assert!(
        near(by_letter.min.x, by_vector.min.x)
            && near(by_letter.max.x, by_vector.max.x)
            && near(by_letter.min.y, by_vector.min.y)
            && near(by_letter.max.y, by_vector.max.y)
            && near(by_letter.min.z, by_vector.min.z)
            && near(by_letter.max.z, by_vector.max.z),
        "cylinder letter axis {by_letter:?} must match vector axis {by_vector:?}"
    );
    let approx = |a: f64, b: f64| (a - b).abs() < 1e-2;
    assert!(approx(by_letter.min.x, 0.0) && approx(by_letter.max.x, 20.0), "{by_letter:?}");
    assert!(approx(by_letter.min.y, 0.0) && approx(by_letter.max.y, 50.0), "{by_letter:?}");

    let cone_bounds = |axis: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "A", "grounded": false, "activate": true}));
        run(&mut s, "occurrence.move", json!({"occurrence": "A:1", "to_matrix": [0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]}));
        run(
            &mut s,
            "solid.cone",
            json!({"radius": "10 mm", "top_radius": "5 mm", "height": "50 mm", "base": [10, 0, 0], "axis": axis, "body_name": "Cone"}),
        );
        s.world_state().unwrap().body("Cone").unwrap().mesh().bounds()
    };
    let cone_letter = cone_bounds(json!("Y"));
    let cone_vector = cone_bounds(json!([0, 1, 0]));
    assert!(
        near(cone_letter.min.x, cone_vector.min.x)
            && near(cone_letter.max.x, cone_vector.max.x)
            && near(cone_letter.min.y, cone_vector.min.y)
            && near(cone_letter.max.y, cone_vector.max.y)
            && near(cone_letter.min.z, cone_vector.min.z)
            && near(cone_letter.max.z, cone_vector.max.z),
        "cone letter axis {cone_letter:?} must match vector axis {cone_vector:?}"
    );
}

/// #31231: an Extrude From a face whose name two bodies share follows that face when an earlier
/// height changes, rather than ask for it to be picked again.
#[test]
fn extrude_from_a_face_two_bodies_name_follows_it_when_its_height_changes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [-20, 0], "corner": [-10, 5]}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [20, 0], "corner": [30, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "h", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [-20, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5", "operation": "join", "from": [-20, 0, 10]}));
    let top = |s: &Session| s.model.state().bodies.iter().map(|b| b.mesh().bounds().max.z).fold(f64::MIN, f64::max);
    assert!((top(&s) - 15.0).abs() < 1e-6);
    for height in [14.0, 8.0] {
        run(&mut s, "parameters.change", json!({"name": "h", "expression": height.to_string()}));
        assert!((top(&s) - (height + 5.0)).abs() < 1e-6, "top {} at h {height}", top(&s));
    }
}

/// A plane name the design does not have is refused as such on a moved part too, not as a plane
/// that the part's placement keeps from being used.
#[test]
fn a_missing_plane_name_is_refused_as_missing_on_a_moved_part() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
    for (command, params) in [
        ("solid.split_body", json!({"body": "B", "plane": "Nope"})),
        ("solid.draft", json!({"faces": [[140, 15, 10]], "angle": 5, "neutral": "Nope"})),
    ] {
        let why = s.execute(command, &params).unwrap_err().to_string();
        assert!(why.contains("no plane `Nope`"), "{command}: {why}");
    }
}

/// Edit Feature as a command (an agent's `timeline.redefine`) with the pick where it is shown, on
/// a part moved 100 mm along x with the root active. The feature has removed its own pick from
/// the finished model (a shell's opened face, a hole's mouth), so it is read on the model the
/// edit builds on: a 40 × 30 × 20 box shelled 2 then 3 mm, and drilled 5 mm wide, 5 then 6 deep.
#[test]
fn redefine_reads_a_pick_its_own_feature_removed() {
    for (command, params, edited, want) in [
        (
            "solid.shell",
            json!({"faces": [[120, 15, 20]], "thickness": 2}),
            json!({"faces": [[120, 15, 20]], "thickness": 3}),
            24000.0 - 34.0 * 24.0 * 17.0,
        ),
        (
            "solid.hole",
            json!({"position": [120, 15, 20], "diameter": 5, "depth": 5, "tip_angle": 180}),
            json!({"position": [120, 15, 20], "diameter": 5, "depth": 6, "tip_angle": 180}),
            24000.0 - PI * 2.5 * 2.5 * 6.0,
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
        let made = run(&mut s, command, params);
        run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": command, "params": edited}));
        let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-3, "{command}: {got}, want {want}");
    }
}

/// What a script reads with `timeline.inspect` in a turned, moved component and sends back through
/// `timeline.redefine` keeps the feature (#37460).
///
/// The component takes its point (x, y, z) to the world point (100 - y, 20 + x, z), so a world
/// direction (u, v, w) is (v, -u, w) in it: world X is the component's -Y.
#[test]
fn redefine_keeps_vectors_sent_back_as_inspected() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "A", "grounded": false, "activate": true}));
    run(&mut s, "occurrence.move", json!({"occurrence": "A:1", "to_matrix": [0, -1, 0, 100, 1, 0, 0, 20, 0, 0, 1, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 10], "p1": [45, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    // The revolve's axis is the component's X axis: in the world, through (100, 20, 0) along Y.
    let ring = run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "P", "axis": {"origin": [100, 20, 0], "dir": [0, 1, 0]}, "angle": "90 deg", "operation": "new"}),
    )["feature"]
        .clone();
    let moved =
        run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [5, 0, 0], "origin": [100, 20, 0], "axis": [1, 0, 0], "angle": "90 deg"}))
            ["feature"]
            .clone();
    let round = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Block"], "axis": {"origin": [100, 50, 0], "dir": [1, 0, 0]}, "count": 2}))
        ["feature"]
        .clone();
    let row =
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}))["feature"].clone();
    let read = |s: &mut Session, feature: &serde_json::Value| run(s, "timeline.inspect", json!({"feature": feature}))["definition"].clone();
    let redefine = |s: &mut Session, feature: &serde_json::Value, command: &str, params: serde_json::Value| {
        run(s, "timeline.redefine", json!({"feature": feature, "command": command, "params": params}));
    };

    let before = read(&mut s, &ring);
    let axis = json!({"origin": before["axis"]["origin"], "dir": before["axis"]["dir"]});
    redefine(&mut s, &ring, "solid.revolve", json!({"sketch": "P", "axis": axis, "angle": "90 deg", "operation": "new"}));
    assert_eq!(read(&mut s, &ring)["axis"], before["axis"]);

    let before = read(&mut s, &moved);
    let same =
        json!({"bodies": ["Block"], "translate": before["translate"], "origin": before["origin"], "axis": before["rotate_axis"], "angle": "90 deg"});
    redefine(&mut s, &moved, "solid.move", same.clone());
    let after = read(&mut s, &moved);
    for key in ["translate", "origin", "rotate_axis"] {
        assert_eq!(after[key], before[key], "{key}");
    }

    let before = read(&mut s, &round);
    let axis = json!({"origin": before["pattern"]["origin"], "dir": before["pattern"]["axis"]});
    redefine(&mut s, &round, "solid.pattern.circular", json!({"bodies": ["Block"], "axis": axis, "count": 2}));
    let after = read(&mut s, &round);
    assert_eq!((&after["pattern"]["origin"], &after["pattern"]["axis"]), (&before["pattern"]["origin"], &before["pattern"]["axis"]));

    let before = read(&mut s, &row);
    redefine(&mut s, &row, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": before["pattern"]["dir1"], "count1": 2, "spacing1": 30}));
    assert_eq!(read(&mut s, &row)["pattern"]["dir1"], before["pattern"]["dir1"]);

    // The move saved (0, -5, 0). `world: true` reads those numbers in the world: (-5, 0, 0).
    let number = |v: &serde_json::Value| v.as_f64().or_else(|| v.as_str().and_then(|t| t.parse().ok())).unwrap();
    let translate = |def: serde_json::Value| [0, 1, 2].map(|k| number(&def["translate"][k]));
    assert_eq!(translate(read(&mut s, &moved)), [0.0, -5.0, 0.0]);
    run(&mut s, "timeline.redefine", json!({"feature": moved, "command": "solid.move", "params": same, "world": true}));
    assert_eq!(translate(read(&mut s, &moved)), [-5.0, 0.0, 0.0]);
    // A value that is not the saved one is read in the world, as before: world (0, 7, 0) is (7, 0, 0).
    redefine(&mut s, &moved, "solid.move", json!({"bodies": ["Block"], "translate": [0, 7, 0]}));
    assert_eq!(translate(read(&mut s, &moved)), [7.0, 0.0, 0.0]);
}

/// `timeline.redefine` says what it did with a value that reads two ways (#37460).
#[test]
fn redefine_warns_where_the_two_readings_differ() {
    let block = |s: &mut Session, component: &str, matrix: serde_json::Value| {
        run(s, "component.create", json!({"name": component, "grounded": false, "activate": true}));
        if !matrix.is_null() {
            run(s, "occurrence.move", json!({"occurrence": format!("{component}:1"), "to_matrix": matrix}));
        }
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": component}));
    };
    let redefine = |s: &mut Session, feature: &serde_json::Value, params: serde_json::Value| {
        run(s, "timeline.redefine", json!({"feature": feature, "command": "solid.move", "params": params}))["warning"].clone()
    };

    // Moved 100 along X: the world point (100, 0, 0) is the component's origin (0, 0, 0), and a
    // direction is the same in both.
    let mut s = Session::default();
    block(&mut s, "A", json!([1, 0, 0, 100, 0, 1, 0, 0, 0, 0, 1, 0]));
    let moved = run(
        &mut s,
        "solid.move",
        json!({"bodies": ["A"], "translate": [0, 5, 0], "origin": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}),
    )["feature"]
        .clone();
    let warning =
        redefine(&mut s, &moved, json!({"bodies": ["A"], "translate": [0, 5, 0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
    let warning = warning.as_str().unwrap();
    assert!(warning.contains("Kept as saved") && warning.contains("`origin`") && warning.contains("`world: true`"), "{warning}");
    assert!(!warning.contains("`translate`") && !warning.contains("`axis`"), "{warning}");

    // Turned 90 degrees as well: the component's (0, -5, 0) is the world's (5, 0, 0).
    let mut s = Session::default();
    block(&mut s, "A", json!([0, -1, 0, 100, 1, 0, 0, 20, 0, 0, 1, 0]));
    let moved = run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [5, 0, 0]}))["feature"].clone();
    // 1e-10 from the saved value: read in the world, where (0, -5, 0) is the component's (-5, 0, 0).
    let warning = redefine(&mut s, &moved, json!({"bodies": ["A"], "translate": [0, -5.000_000_000_1, 0]}));
    let warning = warning.as_str().unwrap();
    assert!(warning.contains("Read in the world") && warning.contains("`translate`"), "{warning}");
    assert!(!warning.contains("Kept as saved"), "{warning}");
    let definition = run(&mut s, "timeline.inspect", json!({"feature": moved}))["definition"].clone();
    let x = &definition["translate"][0];
    let x = x.as_f64().or_else(|| x.as_str().and_then(|t| t.parse().ok())).unwrap();
    assert!((x + 5.0).abs() < 1e-6, "{x}");

    // A component at the origin, beside a moved one: both readings agree, so nothing is said.
    let mut s = Session::default();
    block(&mut s, "Away", json!([0, -1, 0, 100, 1, 0, 0, 20, 0, 0, 1, 0]));
    run(&mut s, "component.activate", json!({"component": "root"}));
    block(&mut s, "Home", serde_json::Value::Null);
    let moved = run(&mut s, "solid.move", json!({"bodies": ["Home"], "translate": [5, 0, 0]}))["feature"].clone();
    for x in [5.0, 5.000_000_000_1] {
        assert_eq!(redefine(&mut s, &moved, json!({"bodies": ["Home"], "translate": [x, 0, 0]})), serde_json::Value::Null);
    }
}

/// The Skeleton holds a 40 by 30 sketch and a plane 25 above it. The Case is drawn on the sketch up
/// to the plane, and shelled.
fn case_drawn_on_a_skeleton() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "End"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Case", "parent": "root", "grounded": false}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "profiles": [0], "operation": "new", "body_name": "Case", "to": {"plane": "End"}}));
    run(&mut s, "solid.shell", json!({"faces": [[20, 15, 25]], "thickness": 2}));
    run(&mut s, "component.activate", json!({"component": 0}));
    s
}

/// The design as a release saved it before the place of a body beside its sketch was kept.
fn without_profile_frames(s: &Session) -> String {
    let mut saved: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/107");
    saved.as_object_mut().unwrap().remove("format_pending");
    let mut taken = 0;
    for f in saved["features"].as_array_mut().unwrap() {
        taken += usize::from(f.as_object_mut().unwrap().remove("profile_frame").is_some());
    }
    assert_eq!(taken, 1, "the Case's extrude");
    saved.to_string()
}

/// A part drawn on another component's sketch, up to that component's plane, keeps its shape when it
/// is moved, turned or joined: the sketch and the plane are both read from where it was made. Before,
/// the plane was read from where the part stood, so a joint changed its height and its Shell failed
/// (#12040). An older design, saved without that place, opens as it was and then behaves the same.
#[test]
fn a_part_drawn_up_to_another_components_plane_keeps_its_shape_when_it_moves() {
    let older_text = without_profile_frames(&case_drawn_on_a_skeleton());
    let volume = 40.0 * 30.0 * 25.0 - 36.0 * 26.0 * 23.0;
    for older in [false, true] {
        let open = || if older { Session::new(solidcraft_doc::Document::from_json(&older_text).unwrap()) } else { case_drawn_on_a_skeleton() };
        let check = |s: &mut Session, what: &str| {
            let m = run(s, "inspect.measure", json!({"bodies": ["Case"]}));
            let v = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!(rel(v, volume) < 1e-9, "older {older}, {what}: {v}");
        };
        let mut s = open();
        check(&mut s, "as made");
        run(&mut s, "occurrence.move", json!({"occurrence": "Case:1", "translate": [50, 20, 20]}));
        check(&mut s, "moved");
        run(&mut s, "occurrence.move", json!({"occurrence": "Case:1", "translate": [0, 0, 5], "axis": [1, 0, 0], "angle": "180 deg"}));
        check(&mut s, "turned");

        let mut s = open();
        run(&mut s, "component.create", json!({"name": "Pin", "parent": "root", "grounded": false}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [80, 0, 0], "axis": "Z", "operation": "new", "body_name": "Pin"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let (pin, case) = (json!({"occurrence": "Pin:1", "face": [80, 0, 20]}), json!({"occurrence": "Case:1", "face": [20, 15, 0]}));
        run(&mut s, "joint.create", json!({"type": "rigid", "a": pin, "b": case}));
        check(&mut s, "joined");
    }
}

/// A Revolve up to a point on another part's face, drawn on a sketch outside the assembly that holds
/// both parts, keeps its size when that assembly is moved, since nothing has moved inside it, and
/// when its own part is moved there (#12040).
#[test]
fn a_revolve_up_to_another_part_keeps_its_size_when_it_or_their_assembly_moves() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Asm", "parent": "root", "grounded": false}));
    run(&mut s, "component.create", json!({"name": "Lid", "parent": "Asm", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 10], "length": 20, "width": 50, "height": 30, "operation": "new", "body_name": "Lid"}));
    run(&mut s, "component.activate", json!({"component": "Asm"}));
    run(&mut s, "component.create", json!({"name": "Case", "parent": "Asm", "grounded": false}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "Y", "to": [0, 15, 20], "operation": "new", "body_name": "Case"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let quarter_turn = std::f64::consts::FRAC_PI_4 * 40.0 * 40.0 * 30.0;
    let mut check = |s: &mut Session, what: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Case"]}));
        let v = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, quarter_turn) < 1e-9, "{what}: {v}");
    };
    check(&mut s, "as made");
    let moves = [
        json!({"occurrence": "Asm:1", "translate": [50, 0, 0]}),
        json!({"occurrence": "Case:1", "translate": [50, 20, 20]}),
        json!({"occurrence": "Asm:1", "translate": [0, 0, 7], "axis": [1, 0, 0], "angle": "90 deg"}),
        json!({"occurrence": "Case:1", "translate": [3, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"}),
    ];
    for by in moves {
        run(&mut s, "occurrence.move", by);
        check(&mut s, "moved");
        run(&mut s, "timeline.compute_all", json!({}));
        check(&mut s, "rebuilt");
    }
}

/// Such an older design opens however large it is: 18 sketches of 5,000 lines take more memory as
/// JSON values than an older design may.
#[test]
fn a_large_older_design_with_a_part_drawn_on_another_components_sketch_opens() {
    use super::patch_half_discs_saved::with_large_sketches;
    use solidcraft_doc::{format::read, json_budget};
    let made = case_drawn_on_a_skeleton();
    let text = without_profile_frames(&made);
    let large = with_large_sketches(&text);
    assert!(json_budget::from_str_bounded(&large, json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "larger than an older design may be");
    let (small, opened) = (read(&text).unwrap(), read(&large).unwrap());
    let own = small.features.len();
    assert_eq!(opened.features.len(), own + 18);
    assert_eq!(opened.features[..own], small.features[..]);
    let framed: Vec<_> = opened.features.iter().filter_map(|f| f.profile_frame).collect();
    assert_eq!(framed, made.doc.features.iter().filter_map(|f| f.profile_frame).collect::<Vec<_>>());
}
