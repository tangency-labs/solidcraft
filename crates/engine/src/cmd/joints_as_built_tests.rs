//! An as-built joint made at an origin on one of its parts follows that origin's face or hole as
//! the design changes, instead of holding the frame where it was made.

use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{occ, place, run};
use crate::Session;

/// A 200 x 60 x 10 plate with a 10 mm hole at x = `X` (X = 50), and a 20 x 20 x 20 latch beside
/// it, off the plate.
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "X", "expression": "50 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 60, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": ["X", 30, 0], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Latch"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 100, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    s
}

#[test]
fn an_as_built_joint_at_a_hole_follows_the_hole() {
    let mut s = plate();
    run(&mut s, "joint.origin", json!({"name": "Hole", "occurrence": "Plate", "circle": [55, 30, 8]}));
    let r = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Plate", "b": "Latch", "at": "Hole", "name": "Latch"}));
    assert_eq!(r["conflicts"], json!([]), "{r}");
    let latch = |s: &Session| place(s, "Latch", Vec3::new(40.0, 100.0, 0.0));
    // Made where it is.
    assert!(latch(&s).dist(Vec3::new(40.0, 100.0, 0.0)) < 1e-6, "{:?}", latch(&s));
    for x in [80.0, 150.0, 30.0] {
        run(&mut s, "parameters.change", json!({"name": "X", "expression": format!("{x} mm")}));
        let at = latch(&s);
        assert!(at.dist(Vec3::new(40.0 + x - 50.0, 100.0, 0.0)) < 1e-6, "X {x}: {at:?}");
    }
    // The plate side keeps the hole (found by its face's name); the latch side holds its frame.
    let j = s.doc.assembly.joints.first().cloned();
    assert!(matches!(j.as_ref().map(|j| &j.a.snap), Some(solidcraft_doc::joints::Snap::CircleCenter { face: Some(_), .. })), "{j:?}");
    assert!(matches!(j.as_ref().map(|j| &j.b.snap), Some(solidcraft_doc::joints::Snap::Frame { .. })), "{j:?}");
}

#[test]
fn an_as_built_joint_at_no_origin_or_one_elsewhere_holds_its_frame() {
    let mut s = plate();
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Plate", "b": "Latch", "name": "Here"}));
    let j = s.doc.assembly.joints.first().cloned();
    assert!(
        matches!(
            j.as_ref().map(|j| (&j.a.snap, &j.b.snap)),
            Some((solidcraft_doc::joints::Snap::Frame { .. }, solidcraft_doc::joints::Snap::Frame { .. }))
        ),
        "{j:?}"
    );
    run(&mut s, "parameters.change", json!({"name": "X", "expression": "120 mm"}));
    let at = place(&s, "Latch", Vec3::new(40.0, 100.0, 0.0));
    assert!(at.dist(Vec3::new(40.0, 100.0, 0.0)) < 1e-6, "{at:?}");
}

/// The plate, and a 20 x 20 x 20 block on it (x 40…60, y 20…40, z 10…30) with its own 10 mm hole
/// at x = `Y` (Y = 50), over the plate's.
fn stacked() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "X", "expression": "50 mm"}));
    run(&mut s, "parameters.add", json!({"name": "Y", "expression": "50 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 60, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": ["X", 30, 0], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 20, 10]}));
    run(&mut s, "solid.cylinder", json!({"base": ["Y", 30, 10], "axis": [0, 0, 1], "radius": 5, "height": 20, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    s
}

/// Where two corners of the block are, against where they should be moved by `dx`.
fn block_moved_by(s: &Session, dx: f64) -> bool {
    [Vec3::new(40.0, 20.0, 10.0), Vec3::new(60.0, 40.0, 30.0)].iter().all(|p| place(s, "Block", *p).dist(*p + Vec3::new(dx, 0.0, 0.0)) < 1e-6)
}

fn round_side(snap: Option<&solidcraft_doc::joints::Snap>) -> bool {
    matches!(snap, Some(solidcraft_doc::joints::Snap::CircleCenter { face: Some(_), .. }))
}

#[test]
fn an_as_built_joint_at_the_placed_parts_hole_follows_the_fixed_parts_hole_too() {
    let mut s = stacked();
    // The circle picked is the block's own hole, at its bottom, over the plate's hole.
    let at = json!({"occurrence": "Block", "circle": [55, 30, 10.5]});
    let r = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Plate", "b": "Block", "at": at, "name": "Pinned"}));
    assert_eq!(r["conflicts"], json!([]), "{r}");
    assert!(block_moved_by(&s, 0.0), "made where it is");
    // The plate side is the plate's hole, not a frame held where the joint was made.
    let j = s.doc.assembly.joints.first().cloned();
    assert!(round_side(j.as_ref().map(|j| &j.a.snap)), "{j:?}");
    assert!(round_side(j.as_ref().map(|j| &j.b.snap)), "{j:?}");
    for x in [80.0, 150.0, 30.0] {
        run(&mut s, "parameters.change", json!({"name": "X", "expression": format!("{x} mm")}));
        assert!(block_moved_by(&s, x - 50.0), "X {x}: {:?}", place(&s, "Block", Vec3::new(40.0, 20.0, 10.0)));
    }
}

#[test]
fn an_as_built_joint_at_the_fixed_parts_hole_follows_the_placed_parts_hole_too() {
    let mut s = stacked();
    let at = json!({"occurrence": "Plate", "circle": [55, 30, 9.5]});
    let r = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Plate", "b": "Block", "at": at, "name": "Pinned"}));
    assert_eq!(r["conflicts"], json!([]), "{r}");
    assert!(block_moved_by(&s, 0.0), "made where it is");
    // The block's hole moves 3 mm along its part: the block moves back so its hole stays put.
    run(&mut s, "parameters.change", json!({"name": "Y", "expression": "47 mm"}));
    assert!(block_moved_by(&s, 3.0), "{:?}", place(&s, "Block", Vec3::new(40.0, 20.0, 10.0)));
    run(&mut s, "parameters.change", json!({"name": "X", "expression": "80 mm"}));
    assert!(block_moved_by(&s, 33.0), "{:?}", place(&s, "Block", Vec3::new(40.0, 20.0, 10.0)));
}

#[test]
fn an_as_built_revolute_joint_keeps_its_motion_with_both_holes() {
    // At the plate's hole the motion stays in the plate's frame: the block side may take its hole.
    let mut s = stacked();
    let at = json!({"occurrence": "Plate", "circle": [55, 30, 9.5]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Plate", "b": "Block", "at": at, "name": "Hinge"}));
    assert!(block_moved_by(&s, 0.0), "made where it is");
    let j = s.doc.assembly.joints.first().cloned();
    assert!(round_side(j.as_ref().map(|j| &j.b.snap)), "{j:?}");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    // A quarter turn about the holes' axis: the hole stays, the corner turns about it.
    let hole = place(&s, "Block", Vec3::new(50.0, 30.0, 10.0));
    assert!(hole.dist(Vec3::new(50.0, 30.0, 10.0)) < 1e-6, "{hole:?}");
    let corner = place(&s, "Block", Vec3::new(60.0, 40.0, 30.0));
    let turned = [Vec3::new(40.0, 40.0, 30.0), Vec3::new(60.0, 20.0, 30.0)];
    assert!(turned.iter().any(|p| corner.dist(*p) < 1e-6), "{corner:?}");
    // At the block's hole, whose axis points the other way to the plate's, a plate side on its
    // hole would turn the motion round: it keeps the frame, as before.
    let mut s = stacked();
    let at = json!({"occurrence": "Block", "circle": [55, 30, 10.5]});
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Plate", "b": "Block", "at": at, "name": "Hinge"}));
    assert!(block_moved_by(&s, 0.0), "made where it is");
    let j = s.doc.assembly.joints.first().cloned();
    assert!(matches!(j.as_ref().map(|j| &j.a.snap), Some(solidcraft_doc::joints::Snap::Frame { .. })), "{j:?}");
}

/// A plate `W` = 100 mm long with a hole 10 mm from its far end, and a screw's shank in the hole.
fn plate_and_screw() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "100 mm"}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 40, "height": 5, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": ["W - 10 mm", 20, 0], "radius": 3.25, "height": 5, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Screw"}));
    run(&mut s, "solid.cylinder", json!({"base": [90, 20, -11], "radius": 3, "height": 16}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    s
}

/// What the help of a joint origin and the mechanisms guide for agents say of each form at a hole:
/// when the plate grows 12 mm and its hole moves with its end, a `circle` takes the screw along, a
/// `face` moves it with the face's centre, and a `point` or no `at` leaves it, without an error or
/// a conflict to say so.
#[test]
fn each_joint_origin_at_a_hole_follows_what_its_help_says() {
    let at = |form: &str, pick: [f64; 3]| {
        let mut origin = json!({"occurrence": "Plate"});
        origin[form] = json!(pick);
        origin
    };
    let hole = [90.0, 20.0, 5.0];
    let joined = |origin: Option<serde_json::Value>| {
        let mut p = json!({"type": "rigid", "a": "Plate", "b": "Screw"});
        if let Some(origin) = origin {
            p["at"] = origin;
        }
        ("joint.as_built", p)
    };
    let created =
        |a: serde_json::Value| ("joint.create", json!({"type": "rigid", "flip": true, "a": a, "b": {"occurrence": "Screw", "circle": hole}}));
    for (what, (command, params), moves) in [
        ("a circle by its centre", created(at("circle", hole)), 12.0),
        ("a circle by its rim", created(at("circle", [93.25, 20.0, 5.0])), 12.0),
        ("a face", created(at("face", [5.0, 5.0, 5.0])), 6.0),
        ("a point", created(at("point", hole)), 0.0),
        ("as built at a circle", joined(Some(at("circle", hole))), 12.0),
        ("as built at a point", joined(Some(at("point", hole))), 0.0),
        ("as built without at", joined(None), 0.0),
    ] {
        let mut s = plate_and_screw();
        run(&mut s, command, params);
        let before = place(&s, "Screw", Vec3::new(90.0, 20.0, 5.0));
        run(&mut s, "parameters.change", json!({"name": "W", "expression": "112 mm"}));
        let moved = place(&s, "Screw", Vec3::new(90.0, 20.0, 5.0)) - before;
        assert!(moved.dist(Vec3::new(moves, 0.0, 0.0)) < 1e-6, "{what}: {moved:?}");
        let list = run(&mut s, "joint.list", json!({}));
        assert!(list["errors"] == json!([]) && list["conflicts"] == json!([]), "{what}: {list}");
    }
    // An edge picked on the hole's rim is a point of the rim, not the hole's centre.
    let mut s = plate_and_screw();
    run(&mut s, "joint.origin", json!({"name": "Rim", "occurrence": "Plate", "edge": [93.25, 20, 5]}));
    let rim = s.doc.assembly.origins.first().map(|o| s.doc.origin_world(&s.model.state(), &o.origin));
    let Some(Ok(rim)) = rim else { panic!("{rim:?}") };
    let from_centre = Vec3::new(rim[3][0], rim[3][1], rim[3][2]).dist(Vec3::new(90.0, 20.0, 5.0));
    assert!((from_centre - 3.25).abs() < 0.05, "{from_centre}");
}
