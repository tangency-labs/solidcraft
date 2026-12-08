use solidcraft_math::det::DetMath;
use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;
use solidcraft_kernel::api::record::Vec3;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap()
}
fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}
fn slider() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    s
}
fn rail_value(s: &Session) -> f64 {
    s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().values[0]
}

#[test]
fn joint_pose_contact_reuses_reference_geometry_across_new_placements() {
    let mut s = slider();
    // Measure the swept-contact geometry factory, separately from other joint work.
    super::ContactGeometry::new(&s).unwrap();
    for value in [11., 12., 13., 14.] {
        let result = run(&mut s, "joint.drive", json!({"joint":"Rail","value":value}));
        let (_, work) = crate::kernel::profile::capture(|| super::ContactGeometry::new(&s).unwrap());
        assert!(result["stopped_by_contact"].is_null(), "{result}");
        assert!((rail_value(&s) - value).abs() < 1e-8);
        assert_eq!(work.tessellate_ms, 0., "unchanged contact bodies were tessellated for slider value {value}");
    }
    // Reusing geometry must still stop a genuine collision, including an endpoint beyond it.
    let result = run(&mut s, "joint.drive", json!({"joint":"Rail","value":-30}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    assert!(rail_value(&s).abs() < 2e-3);
}

#[test]
fn slider_cannot_tunnel_to_a_collision_free_endpoint() {
    let mut s = slider();
    let result = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -30}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    assert!(rail_value(&s).abs() < 2e-3, "{}", rail_value(&s));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!((rail_value(&s) - 10.0).abs() < 1e-6, "can move away from contact");
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -100000}));
    assert!((rail_value(&s) + 100000.0).abs() < 1e-6, "disabled contact skips sweep budget");
}

/// Each drive with contact on meshed every body in a contact set again: a body that did not
/// change keeps its contact mesh across drives (and scratch copies), a changed one is meshed anew.
#[test]
fn contact_meshes_are_made_once_per_body() {
    let mut s = slider();
    let meshes = |s: &Session| super::ContactGeometry::new(s).unwrap().bodies.iter().map(|b| b.mesh.clone()).collect::<Vec<_>>();
    let first = meshes(&s);
    assert_eq!(first.len(), 2);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 5}));
    let scratch = s.scratch();
    for again in [meshes(&s), meshes(&scratch)] {
        assert!(first.iter().zip(&again).all(|(a, b)| std::sync::Arc::ptr_eq(a, b)), "the same meshes, not tessellated again");
    }
    // A body that changed is meshed for what it is now.
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [24, 4, 10], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let changed = meshes(&s);
    assert!(changed.iter().zip(&first).any(|(a, b)| !std::sync::Arc::ptr_eq(a, b)));
    assert!(changed.iter().map(|m| m.bounds().max.z).fold(0.0, f64::max) > 11.0, "the joined box is in the contact mesh");
}

#[test]
fn revolute_cannot_cross_a_blocker_between_clear_endpoints() {
    let mut s = Session::default();
    for (name, corner) in [("Arm", [20, -2, -2]), ("Blocker", [-2, 20, -2])] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": corner}));
    }
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Arm", "point": [0,0,0]}, "flip": true, "name": "Pivot"}),
    );
    run(&mut s, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Pivot", "value": "180 deg"}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let angle = s.doc.assembly.joints.iter().find(|j| j.name == "Pivot").unwrap().values[0];
    assert!(angle > 60_f64.to_radians() && angle < 90_f64.to_radians(), "angle={angle}");
    let arm = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, occurrence(&s, "Arm")), Vec3::new(22.0, 0.0, 0.0));
    assert!(arm.y > 20.0 && arm.x > 2.0, "{arm:?}");
}

#[test]
fn linked_slider_uses_effective_travel_for_contact() {
    let mut s = slider();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Input"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": "Input", "point": [0,0,0]}, "flip": true, "name": "Input Joint"}),
    );
    run(&mut s, "joint.drive", json!({"joint": "Input Joint", "value": 1}));
    run(&mut s, "joint.motion_link", json!({"a": "Input Joint", "b": "Rail", "ratio": 10}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Input Joint", "value": -3}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let input = s.doc.assembly.joints.iter().find(|j| j.name == "Input Joint").unwrap().values[0];
    assert!(input.abs() < 2e-4, "{input}");
}

#[test]
fn motion_play_and_sparse_export_share_swept_contact_checks() {
    let mut s = slider();
    run(&mut s, "motion.study", json!({"name": "Crossing", "steps": 100, "keys": [{"joint": "Rail", "points": [[0,10], [100,-30]]}]}));
    let doc = s.doc.clone();
    let exported = run(&mut s, "motion.export", json!({"study": "Crossing", "samples": 2}));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "export leaves document untouched");
    assert!(exported["samples"][1]["stopped_by_contact"].is_object(), "{exported}");
    let played = run(&mut s, "motion.play", json!({"study": "Crossing", "step": 100}));
    assert!(played["stopped_by_contact"].is_object(), "{played}");
    assert!(rail_value(&s).abs() < 2e-3);
}

#[test]
fn over_budget_sweep_errors_and_restores_document() {
    let mut s = slider();
    let doc = s.doc.clone();
    let error = s.execute("joint.drive", &json!({"joint": "Rail", "value": -100000})).unwrap_err();
    assert!(error.to_string().contains("sampling budget"), "{error}");
    assert_eq!(*s.doc, *doc);
    assert!((rail_value(&s) - 10.0).abs() < 1e-6);
}

#[test]
fn thin_tilted_plates_cannot_cross_between_axis_bound_samples() {
    let mut s = Session::default();
    let normal = solidcraft_doc::apply_vector(&solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0), 55_f64.to_radians()), Vec3::Z);
    for name in ["Plate A", "Plate B"] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 0.05, "corner": [-5,-5,-0.025], "body_name": name}));
        run(&mut s, "solid.move", json!({"bodies": [name], "axis": [1,1,0], "angle": "55 deg"}));
    }
    let (a, b) = (occurrence(&s, "Plate A"), occurrence(&s, "Plate B"));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": normal * 2.0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "slider", "a": "Plate A", "b": "Plate B", "at": {"occurrence": 0, "point": [0,0,0], "z": normal}, "name": "Slide"}),
    );
    run(&mut s, "contact.create", json!({"occurrences": ["Plate A", "Plate B"]}));
    let result = run(&mut s, "joint.drive", json!({"joint": "Slide", "value": -4}));
    assert!(result["stopped_by_contact"].is_object(), "{result}");
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().values[0];
    assert!(value > -2.0 && value < -1.9, "{value}");
}

/// A slider carrying a sphere or a box with a rounded edge stops where it meets a block 5 mm
/// away (the sphere's and the box's near sides at x = 15, the block's at 10): ordinary curved
/// bodies sweep within the contact sampling budget, however their faces are meshed.
#[test]
fn ordinary_curved_bodies_stop_at_their_contact_within_the_sampling_budget() {
    for curved in ["sphere", "fillet"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Blocker"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,-5,-5]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Curved"}));
        if curved == "sphere" {
            run(&mut s, "solid.sphere", json!({"radius": 5, "center": [20,0,0]}));
        } else {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [15,-5,-5]}));
            run(&mut s, "solid.fillet", json!({"edges": [[15,-5,0]], "radius": 2}));
        }
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "slider", "a": 0, "b": "Curved", "at": {"occurrence": 0, "point": [0,0,0], "z": [1,0,0]}, "name": "Slide"}),
        );
        run(&mut s, "contact.create", json!({"occurrences": ["Blocker", "Curved"]}));
        let result = run(&mut s, "joint.drive", json!({"joint": "Slide", "value": -30}));
        assert!(result["stopped_by_contact"].is_object(), "{curved}: {result}");
        let value = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().values[0];
        assert!(value > -5.02 && value < -4.9, "{curved}: {value}");
    }
}

#[test]
fn initially_overlapping_assembly_can_move_out_for_recovery() {
    let mut s = slider();
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    run(&mut s, "contact.enable_sets", json!({"enabled": true}));
    assert!(!run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
    let result = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!(result["stopped_by_contact"].is_null(), "recovery must not stick: {result}");
    assert!((rail_value(&s) - 10.0).abs() < 1e-6);
    assert!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().unwrap().is_empty());
}

/// A component of its own called `name`, with the bodies `parts` make in it.
fn part(s: &mut Session, name: &str, parts: &[(&str, Value)]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": name}));
    for (command, p) in parts {
        run(s, command, p.clone());
    }
}

/// `b` joined to the world by a `kind` joint along or about `z` through the origin, in a contact set
/// with `a`.
fn jointed(s: &mut Session, kind: &str, z: [f64; 3], a: &str, b: &str) {
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": z});
    run(s, "joint.as_built", json!({"type": kind, "a": 0, "b": b, "at": at, "name": "Joint"}));
    run(s, "contact.create", json!({"occurrences": [a, b]}));
}

/// Drives the joint of [`jointed`]: where it ends, and whether contact stopped it.
fn drive(s: &mut Session, value: Value) -> (f64, bool) {
    let result = run(s, "joint.drive", json!({"joint": "Joint", "value": value}));
    let value = s.doc.assembly.joints.iter().find(|j| j.name == "Joint").unwrap().values[0];
    (value, result["stopped_by_contact"].is_object())
}

/// How many pairs of the design's contact sets are decided on outlines where they stand.
fn flat_pairs(s: &Session) -> usize {
    let g = super::ContactGeometry::new(s).unwrap();
    let frames = g.frames(s).unwrap();
    g.pairs.iter().filter(|(a, b, ..)| g.flat_pair((*a, *b), &frames).is_some()).count()
}

/// An arm 24 wide with a round end, from the origin along x, its underside at `z`.
fn arm(s: &mut Session, z: f64) {
    let end = json!({"radius": 12, "height": 10, "base": [120, 0, z], "operation": "join"});
    part(s, "Arm", &[("solid.box", json!({"length": 120, "width": 24, "height": 10, "corner": [0, -12, z]})), ("solid.cylinder", end)]);
}

/// Where the arm's side meets a post of radius 10 at (70, 70), turning about z from x: 22 from the
/// post's centre to the arm's middle line; and how far along the arm.
fn arm_meets_post() -> (f64, f64) {
    let out = 70_f64.det_hypot(70.0);
    (std::f64::consts::FRAC_PI_4 - (22.0 / out).det_asin(), (out * out - 22.0 * 22.0).sqrt())
}

/// An arm turned into a round post, both flat parts, comes to rest within a thousandth of a millimetre
/// of it and not past it, from wherever it starts.
#[test]
fn a_flat_arm_stops_on_a_round_post() {
    let mut s = Session::default();
    part(&mut s, "Post", &[("solid.cylinder", json!({"radius": 10, "height": 10, "base": [70, 70, 0]}))]);
    arm(&mut s, 0.0);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Post", "Arm");
    assert_eq!(flat_pairs(&s), 1);
    let (want, lever) = arm_meets_post();
    assert!((want.to_degrees() - 32.159_745).abs() < 1e-6);
    for from in ["0 deg", "-70 deg", "31.7 deg"] {
        assert!(!drive(&mut s, json!(from)).1);
        for _ in 0..2 {
            let (angle, stopped) = drive(&mut s, json!("80 deg"));
            let gap = (want - angle) * lever;
            assert!(stopped && gap > 0.0 && gap < 1e-3, "from {from}: {} deg, {gap} mm short", angle.to_degrees());
        }
    }
}

/// The same arm lying on a plate the post stands on, their faces together or a rounding error off it
/// either way: it turns freely on the plate, and stops on the post.
#[test]
fn an_arm_turns_on_the_plate_it_rests_on_and_stops_on_its_post() {
    for off in [0.0, 1e-9, -1e-9] {
        let mut s = Session::default();
        let post = json!({"radius": 10, "height": 20, "base": [70, 70, 0], "operation": "join"});
        part(
            &mut s,
            "Plate",
            &[("solid.box", json!({"length": 300, "width": 300, "height": 10, "corner": [-150, -150, -10]})), ("solid.cylinder", post)],
        );
        arm(&mut s, off);
        jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Plate", "Arm");
        let (angle, stopped) = drive(&mut s, json!("-90 deg"));
        assert!(!stopped && (angle + std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{off}: {angle}");
        let (want, lever) = arm_meets_post();
        for _ in 0..2 {
            let (angle, stopped) = drive(&mut s, json!("80 deg"));
            let gap = (want - angle) * lever;
            assert!(stopped && gap > 0.0 && gap < 1e-3, "{off}: {} deg, {gap} mm short", angle.to_degrees());
        }
    }
}

/// A block resting on a plate, its cap on the plate's or a rounding error off it either way: pressed
/// into the plate it stays where it is, and it can be lifted off and put back.
#[test]
fn a_block_resting_on_a_plate_cannot_be_pressed_into_it() {
    for off in [0.0, 1e-9, -1e-9, 1e-7, -1e-7] {
        let mut s = Session::default();
        part(&mut s, "Plate", &[("solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}))]);
        part(&mut s, "Block", &[("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 40, 10.0 + off]}))]);
        jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Plate", "Block");
        for _ in 0..2 {
            let (value, stopped) = drive(&mut s, json!(-5));
            assert!(stopped && value.abs() <= 1e-6, "{off}: {value}");
        }
        let (value, stopped) = drive(&mut s, json!(5));
        assert!(!stopped && (value - 5.0).abs() < 1e-9, "{off}: {value}");
        let (value, stopped) = drive(&mut s, json!(-5));
        assert!(stopped && value > -1e-6 && value < 1e-3, "{off}: {value}");
    }
}

/// A stepped plug slides down into a pocket: its foot goes in with 0.5 mm of room all round, and its
/// flange meets the top of the block after 31 - 20 = 11, before the foot, at 25, would meet the
/// pocket's floor at 12.
#[test]
fn a_stepped_plug_stops_on_its_flange() {
    let mut s = Session::default();
    let pocket = json!({"length": 20, "width": 20, "height": 8, "corner": [10, 10, 12], "operation": "cut"});
    part(&mut s, "Block", &[("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0]})), ("solid.box", pocket)]);
    let flange = json!({"length": 30, "width": 30, "height": 5, "corner": [5, 5, 31], "operation": "join"});
    part(&mut s, "Plug", &[("solid.box", json!({"length": 19, "width": 19, "height": 6, "corner": [10.5, 10.5, 25]})), ("solid.box", flange)]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Plug");
    assert_eq!(flat_pairs(&s), 1);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-30));
        assert!(stopped && value > -11.0 && value < -11.0 + 1e-3, "{value}");
    }
}

/// Parts that are not flat along one direction are decided on their solids: a chamfered block, its near
/// side at x = 15, and a box turned about (1, 1, 1), slid at a wall at x = 10.
#[test]
fn parts_not_flat_along_one_direction_stop_on_their_solids() {
    let turn = 30_f64.to_radians();
    // How far the box, 5 from its middle to each side, reaches along x: 5 times its axes' x put together.
    let (c, d) = (turn.det_cos(), (1.0 - turn.det_cos()) / 3.0);
    let reach = 5.0 * ((c + d).abs() + (d - turn.det_sin() / 3_f64.sqrt()).abs() + (d + turn.det_sin() / 3_f64.sqrt()).abs());
    let shape = |name: &str| match name {
        "chamfered" => ("solid.chamfer", json!({"edges": [[15, -5, 0], [15, 0, 5]], "distance": 2})),
        _ => ("solid.move", json!({"bodies": ["Body"], "axis": [1, 1, 1], "origin": [20, 0, 0], "angle": "30 deg"})),
    };
    for (name, want) in [("chamfered", -5.0), ("turned", -(20.0 - reach - 10.0))] {
        let mut s = Session::default();
        part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 50, "corner": [0, -25, -25]}))]);
        let block = json!({"length": 10, "width": 10, "height": 10, "corner": [15, -5, -5], "body_name": "Body"});
        part(&mut s, "Block", &[("solid.box", block), shape(name)]);
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Block");
        assert_eq!(flat_pairs(&s), 0, "{name}");
        let (value, stopped) = drive(&mut s, json!(-30));
        assert!(stopped && value > want - 1e-6 && value < want + 1e-6, "{name}: {value} {want}");
    }
}

/// A carriage of a box and a ball slides at a wall, its face at x = 10: the box is decided on outlines
/// and the ball on the solids in the same drive, and whichever is in front stops it. The ball's near
/// side is at 20 - 5 = 15, so it meets the wall after 5; the box's after how far its near face is from
/// the wall.
#[test]
fn a_flat_and_a_round_part_stop_one_drive_whichever_is_first() {
    for (front, want, tol) in [(17.0, -5.0, 0.1), (13.0, -3.0, 1e-3), (15.5, -5.0, 0.1), (14.5, -4.5, 1e-3)] {
        let mut s = Session::default();
        part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 50, "height": 20, "corner": [0, -10, -10]}))]);
        let ball = json!({"radius": 5, "center": [20, 25, 0], "operation": "new"});
        part(
            &mut s,
            "Carriage",
            &[("solid.box", json!({"length": 6, "width": 10, "height": 10, "corner": [front, -5, -5]})), ("solid.sphere", ball)],
        );
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Carriage");
        assert_eq!(flat_pairs(&s), 1, "one pair on outlines, one on solids");
        let (value, stopped) = drive(&mut s, json!(-30));
        // Short of contact, never past it.
        assert!(stopped && value > want - 2e-5 && value < want + tol, "{front}: {value}");
        // Where both are in the wall, the box is found on its outlines and the ball on the solids.
        let g = super::ContactGeometry::new(&s).unwrap();
        run(&mut s, "contact.enable_sets", json!({"enabled": false}));
        drive(&mut s, json!(-10));
        let mut flat: Vec<bool> = g.overlaps(&s, &mut super::Spent::default(), true).unwrap().iter().map(super::Overlap::is_flat).collect();
        flat.sort_unstable();
        assert_eq!(flat, [false, true], "{front}");
    }
}

/// A bar slides along x with a lug on top, under a roof with a rib hanging from it. The bar's end meets
/// the wall after 1.7, and before that the lug, as thick as the rib, meets the rib after `gap` and would
/// be past it after `gap` and twice that thickness: between two samples, 2.5 apart (a quarter of the
/// parts' width of 10), where the first finds the bar alone in the wall. It stops at the rib. (An upright hole in each part
/// leaves them one way to be read, with the lug and the bar in layers of their own.)
#[test]
fn a_lug_stops_at_a_rib_passed_between_two_samples() {
    for (gap, thick) in [(0.4, 0.5), (0.2, 0.2), (1.0, 0.05), (0.02, 0.03)] {
        let mut s = Session::default();
        let block = |from: [f64; 2], z: [f64; 2], operation: &str| {
            let size = [from[1] - from[0], z[1] - z[0]];
            ("solid.box", json!({"length": size[0], "width": 10, "height": size[1], "corner": [from[0], 0, z[0]], "operation": operation}))
        };
        let hole = |x: f64| ("solid.cylinder", json!({"radius": 1, "height": 30, "base": [x, 5, 0], "operation": "cut"}));
        let rib = -10.0 + gap;
        part(
            &mut s,
            "Frame",
            &[
                block([1.7, 20.0], [0.0, 20.0], "new"),
                block([-20.0, 20.0], [20.0, 30.0], "join"),
                block([rib, rib + thick], [11.0, 20.0], "join"),
                hole(15.0),
            ],
        );
        part(&mut s, "Bar", &[block([-20.0, 0.0], [0.0, 10.0], "new"), block([-10.0 - thick, -10.0], [10.0, 19.0], "join"), hole(-15.0)]);
        jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Frame", "Bar");
        let g = super::ContactGeometry::new(&s).unwrap();
        assert_eq!((flat_pairs(&s), g.step), (1, 2.5));
        assert!(g.bodies.iter().all(|b| b.outlines().len() == 1), "read along z alone");
        let (value, stopped) = drive(&mut s, json!(10));
        // The frame's box is 40 x 10 x 30, and a touch a millionth of its diagonal.
        let bands = (gap - value) / (2600_f64.sqrt() * 1e-6);
        assert!(stopped && bands > 1.4 && bands < 2.1, "rib after {gap}: {value}, {bands} bands short");
    }
}

/// A rod slides down a bore along its own axis, a collar on it above a lip in the bore. The rod's end
/// meets the floor after 1.7, and before that the collar, 0.5 thick as the lip is, meets the lip after 0.4
/// and would be through it after 1.4. The samples are over 3 apart, and the first finds the rod alone in
/// the floor: the collar is over the lip at one end of the way there and under it at the other. It stops
/// on the lip.
#[test]
fn a_collar_stops_on_a_lip_passed_between_two_samples() {
    let mut s = Session::default();
    let round = |r: f64, from: f64, to: f64, operation: &str| {
        ("solid.cylinder", json!({"radius": r, "height": to - from, "base": [0, 0, from], "operation": operation}))
    };
    let housing = ("solid.box", json!({"length": 30, "width": 30, "height": 40, "corner": [-15, -15, 0]}));
    part(&mut s, "Housing", &[housing, round(10.0, 5.0, 20.0, "cut"), round(6.0, 20.0, 20.5, "cut"), round(10.0, 20.5, 40.0, "cut")]);
    part(&mut s, "Rod", &[round(4.0, 6.7, 50.0, "new"), round(7.0, 20.9, 21.4, "join")]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Housing", "Rod");
    let g = super::ContactGeometry::new(&s).unwrap();
    assert!(flat_pairs(&s) == 1 && g.step > 3.0, "{}", g.step);
    for _ in 0..2 {
        let (value, stopped) = drive(&mut s, json!(-30));
        // The housing's box is 30 x 30 x 40, and a touch a millionth of its diagonal.
        let bands = (0.4 + value) / (3400_f64.sqrt() * 1e-6);
        assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
    }
}

/// One body 20 m long does not keep the others apart: a touch is a thousandth of a millimetre at most.
/// The block is 5.3 from the wall, which no sample of the drive lands on.
#[test]
fn a_large_body_does_not_keep_small_ones_apart() {
    let mut s = Session::default();
    part(&mut s, "Wall", &[("solid.box", json!({"length": 10, "width": 20000, "height": 20, "corner": [0, -10000, 0]}))]);
    part(&mut s, "Block", &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [15.3, 0, 0]}))]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Wall", "Block");
    let (value, stopped) = drive(&mut s, json!(-30));
    assert!(stopped && value + 5.3 > 1.4e-3 && value + 5.3 < 2.1e-3, "{value}");
}

/// The post in a component of a component that is turned and moved to where the arm meets it.
#[test]
fn a_part_in_a_moved_component_stops_the_arm_where_it_stands() {
    let mut s = Session::default();
    part(
        &mut s,
        "Holder",
        &[("component.create", json!({"name": "Post"})), ("solid.cylinder", json!({"radius": 10, "height": 10, "base": [30, 0, 0]}))],
    );
    let holder = occurrence(&s, "Holder");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": holder, "grounded": false}));
    // A quarter turn about z takes the post's (30, 0) to (0, 30), and the move to (70, 70).
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "axis": [0, 0, 1], "angle": "90 deg", "translate": [70, 40, 0]}));
    arm(&mut s, 0.0);
    jointed(&mut s, "revolute", [0.0, 0.0, 1.0], "Holder", "Arm");
    assert_eq!(flat_pairs(&s), 1);
    let (want, lever) = arm_meets_post();
    let (angle, stopped) = drive(&mut s, json!("80 deg"));
    let gap = (want - angle) * lever;
    assert!(stopped && gap > 0.0 && gap < 1e-3, "{} deg, {gap} mm short", angle.to_degrees());
}

/// Flat parts past the outlines' budget are intersected, and stop the same motion at the same place.
#[test]
fn flat_parts_past_the_outlines_budget_stop_on_their_solids() {
    let mut s = slider();
    let g = super::ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    // From 10, the gap between the two boxes, to -5, half way into each other.
    let mut place = |s: &mut Session, t: f64| {
        run(s, "joint.drive", json!({"joint": "Rail", "value": 10.0 - 15.0 * t}));
    };
    for compared in [0, super::MAX_COMPARED] {
        let mut spent = super::Spent { compared, ..Default::default() };
        place(&mut s, 0.0);
        assert!(g.overlaps(&s, &mut spent, true).unwrap().is_empty());
        place(&mut s, 1.0);
        let hits = g.overlaps(&s, &mut spent, true).unwrap();
        assert_eq!(hits.iter().map(super::Overlap::is_flat).collect::<Vec<_>>(), [compared == 0]);
        let (t, hits) = g.first_contact(&mut s, &mut place, super::Bracket { lo: 0.0, hi: 1.0, hits }, &mut spent).unwrap();
        let gap = 10.0 - 15.0 * t;
        assert!(hits.len() == 1 && gap > -1e-9 && gap < 1e-4, "{compared}: {gap}");
    }
}

/// A box `from` to `to` along x and `z`, 10 wide from y = 0, made by `operation`.
fn slab(from: f64, to: f64, z: [f64; 2], operation: &str) -> (&'static str, Value) {
    ("solid.box", json!({"length": to - from, "width": 10, "height": z[1] - z[0], "corner": [from, 0, z[0]], "operation": operation}))
}

/// The rib of [`a_lug_stops_at_a_rib_passed_between_two_samples`] (0.4 from the lug, both 0.5 thick)
/// as a body of its own: the drive samples a quarter of its thickness apart, finds the lug in it, and
/// stops there, 0.4 along, not at the wall after 1.7.
#[test]
fn a_lug_stops_at_a_rib_of_its_own() {
    let mut s = Session::default();
    let hole = |x: f64| ("solid.cylinder", json!({"radius": 1, "height": 30, "base": [x, 5, 0], "operation": "cut"}));
    let rib = -9.6;
    part(
        &mut s,
        "Frame",
        &[slab(1.7, 20.0, [0.0, 20.0], "new"), slab(-20.0, 20.0, [20.0, 30.0], "join"), hole(15.0), slab(rib, rib + 0.5, [11.0, 20.0], "new")],
    );
    part(&mut s, "Bar", &[slab(-20.0, 0.0, [0.0, 10.0], "new"), slab(-10.5, -10.0, [10.0, 19.0], "join"), hole(-15.0)]);
    jointed(&mut s, "slider", [1.0, 0.0, 0.0], "Frame", "Bar");
    let g = super::ContactGeometry::new(&s).unwrap();
    assert_eq!((g.bodies.len(), g.step), (3, 0.125));
    let (value, stopped) = drive(&mut s, json!(10));
    let bands = (0.4 - value) / (2600_f64.sqrt() * 1e-6);
    assert!(stopped && bands > 1.4 && bands < 2.1, "{value}, {bands} bands short");
}

/// The stepped plug of [`a_stepped_plug_stops_on_its_flange`] closed in on with the outlines' budget
/// spent at the sample and the intersections' too: the search of the way there runs out of work,
/// which the drive is told, instead of a contact where it started.
#[test]
fn running_out_of_work_on_the_way_to_a_contact_is_no_contact() {
    let mut s = Session::default();
    let pocket = json!({"length": 20, "width": 20, "height": 8, "corner": [10, 10, 12], "operation": "cut"});
    part(&mut s, "Block", &[("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0]})), ("solid.box", pocket)]);
    let flange = json!({"length": 30, "width": 30, "height": 5, "corner": [5, 5, 31], "operation": "join"});
    part(&mut s, "Plug", &[("solid.box", json!({"length": 19, "width": 19, "height": 6, "corner": [10.5, 10.5, 25]})), ("solid.box", flange)]);
    jointed(&mut s, "slider", [0.0, 0.0, 1.0], "Block", "Plug");
    let g = super::ContactGeometry::new(&s).unwrap();
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    // From where it stands to 15 down, 4 past the flange's contact.
    let mut place = |s: &mut Session, t: f64| {
        run(s, "joint.drive", json!({"joint": "Joint", "value": -30.0 * t}));
    };
    place(&mut s, 0.5);
    let frames = g.frames(&s).unwrap();
    let compared: usize = g.pairs.iter().filter_map(|(a, b, ..)| g.flat_pair((*a, *b), &frames)).map(|p| p.compared()).sum();
    let mut spent = super::Spent { compared: super::MAX_COMPARED - compared, intersections: super::MAX_INTERSECTIONS };
    let hits = g.overlaps(&s, &mut spent, true).unwrap();
    assert_eq!(hits.iter().map(super::Overlap::is_flat).collect::<Vec<_>>(), [true]);
    let found = g.first_contact(&mut s, &mut place, super::Bracket { lo: 0.0, hi: 0.5, hits }, &mut spent);
    match found {
        Err(e) => assert_eq!(super::ran_out(&e), Some("intersections"), "{e}"),
        Ok((t, hits)) => panic!("a contact at {t} with {}", hits.len()),
    }
}

/// A box from `lo` to `hi`, made by `operation`.
fn block(lo: [f64; 3], hi: [f64; 3], operation: &str) -> (&'static str, Value) {
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    ("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": lo, "operation": operation}))
}

/// A parallelogram linkage: two cranks 100 long, hanging from (0, 0, 100) and (0, 40, 100) on a base and
/// turning about x, carry a coupler 20 x 60 x 20 level round a circle. Driven from -0.0015 to 0.0025 rad
/// (in one sample), the coupler starts resting on the base's plate, dips 100 (1 - cos 0.0015) = 0.0001125
/// into it at the bottom of the circle, and comes up again before the end, where it is in the base's
/// wall. With the wall met past the dip (at 0.002 rad, 0.0000875 above the plate) the drive stops at the
/// wall, clear of the plate, having passed through the dip between two placements it checks; with the
/// wall met in the dip (at 0.0005 rad, 0.0001 into the plate) it finds the coupler in the plate there and
/// stays where it started. Unchanged main stays where it started in both: the coupler's gap to the base,
/// on which it rests, is none.
#[test]
fn a_level_part_carried_round_a_circle_into_its_base_between_two_samples() {
    let (r, from, to) = (100.0_f64, -0.0015_f64, 0.0025_f64);
    let (y0, z0) = (r * from.det_sin(), 100.0 - r * from.det_cos());
    let top = z0 - 20.0;
    for (wall_at, stop_at) in [(0.002_f64, Some(0.002_f64)), (0.0005, None)] {
        let mut s = Session::default();
        let wall = 50.0 + r * wall_at.det_sin();
        part(&mut s, "Base", &[block([-20.0, -30.0, -30.0], [20.0, 80.0, top], "new"), block([-20.0, wall, -30.0], [20.0, 80.0, 20.0], "join")]);
        part(&mut s, "Coupler", &[block([-10.0, y0 - 10.0, top], [10.0, y0 + 50.0, z0], "new")]);
        part(&mut s, "Crank", &[block([-1.0, y0 - 1.0, z0 + 20.0], [1.0, y0 + 1.0, z0 + 22.0], "new")]);
        part(&mut s, "Rocker", &[block([-1.0, y0 + 39.0, z0 + 20.0], [1.0, y0 + 41.0, z0 + 22.0], "new")]);
        let base = occurrence(&s, "Base");
        run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
        for (name, a, b, p) in [
            ("Joint", "Base", "Crank", [0.0, 0.0, 100.0]),
            ("Crank pin", "Crank", "Coupler", [0.0, y0, z0]),
            ("Rocker pin", "Coupler", "Rocker", [0.0, y0 + 40.0, z0]),
            ("Rocker", "Base", "Rocker", [0.0, 40.0, 100.0]),
        ] {
            let at = |o: &str| json!({"occurrence": o, "point": p, "z": [1, 0, 0]});
            let made = run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": name}));
            assert_eq!(made["conflicts"].as_array().map(Vec::len), Some(0), "{made}");
        }
        run(&mut s, "contact.create", json!({"occurrences": ["Base", "Coupler"]}));
        let g = super::ContactGeometry::new(&s).unwrap();
        let (value, stopped) = drive(&mut s, json!(format!("{} deg", (to - from).to_degrees())));
        let angle = from + value;
        let frames = g.frames(&s).unwrap();
        assert!(g.overlaps(&s, &mut super::Spent::default(), true).unwrap().is_empty(), "{wall_at}: in the base at {angle}");
        assert!(g.pairs.iter().all(|(a, b, ..)| g.flat_pair((*a, *b), &frames).is_some()), "{wall_at}: decided on outlines");
        match stop_at {
            // The base's box is 40 x 110 x 50, and a touch a millionth of its diagonal.
            Some(at) => {
                let bands = r * (at.det_sin() - angle.det_sin()) / (16_200_f64.sqrt() * 1e-6);
                assert!(stopped && bands > 1.4 && bands < 2.1, "{wall_at}: {angle}, {bands} bands short");
            }
            None => assert!(stopped && value.abs() < 1e-12, "{wall_at}: {angle}"),
        }
    }
}
