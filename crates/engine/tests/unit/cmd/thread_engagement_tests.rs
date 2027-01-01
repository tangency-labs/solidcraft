//! `inspect.clearance` and `inspect.interference` tell a library screw in a tapped hole of its
//! own thread apart from a collision (#24110).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn len(v: &Value, key: &str) -> usize {
    v[key].as_array().map_or(0, Vec::len)
}

/// A 10 mm plate whose top face is at z = 0, with a tapped `thread` hole going down at x = `x`, and
/// a cosmetic-thread socket head cap screw of `size` inserted at the origin, its axis along z.
/// Returns the session and the world names of the screw and the plate.
fn plate_and_screw(thread: &str, x: f64, size: &str) -> (Session, String, String) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [-20, -15, -10], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [x, 0, 0], "direction": [0, 0, -1], "thread": thread}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": size, "length": 20}));
    let world = s.world_state().unwrap();
    let screw = world.threads.iter().find(|t| !t.internal).unwrap();
    assert!(screw.axis_point.x.abs() < 1e-6 && screw.axis_point.y.abs() < 1e-6 && screw.axis.z.abs() > 0.999, "{screw:?}");
    let tapped = world.threads.iter().find(|t| t.internal).unwrap();
    let names = (screw.body.clone(), tapped.body.clone());
    drop(world);
    (s, names.0, names.1)
}

#[test]
fn a_screw_in_its_tapped_hole_is_a_thread_engagement() {
    let (mut s, screw, plate) = plate_and_screw("M6", 0.0, "M6");
    let c = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(len(&c, "overlaps"), 1, "reported as any overlap by default: {c}");
    let engagements = c["thread_engagements"].as_array().unwrap();
    assert_eq!(engagements.len(), 1, "{c}");
    let e = &engagements[0];
    assert_eq!((e["a"].as_str().unwrap(), e["b"].as_str().unwrap()), (screw.as_str(), plate.as_str()), "{c}");
    assert!(e["designation"].as_str().unwrap().starts_with("M6"), "{c}");
    let length = e["engagement_length_mm"].as_f64().unwrap();
    assert!(length > 0.5 && length <= 10.0 + 1e-6, "the threads overlap within the plate's 10 mm: {c}");

    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!((i["count"].as_u64(), len(&i, "interferences")), (Some(1), 1), "{i}");
    assert_eq!(i["thread_engagements"], c["thread_engagements"], "both commands classify alike");
}

#[test]
fn ignoring_thread_engagement_leaves_the_pair_out_of_the_findings() {
    let (mut s, _, _) = plate_and_screw("M6", 0.0, "M6");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true, "clearance": 1}));
    assert_eq!((len(&c, "overlaps"), len(&c, "near")), (0, 0), "{c}");
    assert_eq!(len(&c, "thread_engagements"), 1, "still said: {c}");
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "interferences")), (Some(0), 0), "{i}");
    assert_eq!(len(&i, "thread_engagements"), 1, "{i}");
    // False is the default.
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": false}));
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": null}));
    assert_eq!(i["count"], 1, "{i}");
}

#[test]
fn another_thread_is_still_a_collision() {
    // An M8 screw forced into an M6 tapped hole.
    let (mut s, _, _) = plate_and_screw("M6", 0.0, "M8");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true}));
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
}

#[test]
fn a_screw_off_the_holes_axis_is_still_a_collision() {
    // The M6 screw sits 1.5 mm from the M6 tapped hole's axis.
    let (mut s, _, _) = plate_and_screw("M6", 1.5, "M6");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true}));
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(i["count"], 1, "{i}");
}

#[test]
fn without_threads_the_reply_is_as_before() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [9, 9, 9], "operation": "new", "body_name": "B"}));
    for p in [json!({}), json!({"ignore_thread_engagement": true})] {
        let c = run(&mut s, "inspect.clearance", p.clone());
        assert_eq!(len(&c, "overlaps"), 1, "{c}");
        assert!(c.get("thread_engagements").is_none(), "{c}");
        let i = run(&mut s, "inspect.interference", p);
        assert_eq!(i["count"], 1, "{i}");
        assert!(i.get("thread_engagements").is_none(), "{i}");
    }
}

#[test]
fn a_flag_that_is_not_a_boolean_is_refused() {
    let mut s = crate::session();
    for id in ["inspect.clearance", "inspect.interference"] {
        let e = s.execute(id, &json!({"ignore_thread_engagement": "yes"})).unwrap_err().to_string();
        assert!(e.contains("ignore_thread_engagement"), "{id}: {e}");
    }
}

/// The report's script (#27481): a 10 mm block with an M4 tapped hole along z through its middle,
/// and a 20 mm M4 rod in it on the same axis, each thread cut into its body (`modeled`) or
/// cosmetic. `rod` is the rod's diameter and thread.
fn block_and_rod(hole_modeled: bool, rod_modeled: bool, rod: (f64, &str)) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 5], "name": "Block", "body_name": "Block"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"diameter": 3.3, "height": 10, "base": [0, 0, 0], "operation": "cut", "targets": ["Block"], "name": "TapDrill"}),
    );
    run(&mut s, "solid.thread", json!({"face": [1.65, 0, 5], "designation": "M4x0.7", "modeled": hole_modeled, "name": "TapM4"}));
    run(&mut s, "solid.cylinder", json!({"diameter": rod.0, "height": 20, "base": [0, 0, 0], "name": "Rod", "body_name": "Screw"}));
    run(&mut s, "solid.thread", json!({"face": [rod.0 / 2.0, 0, 15], "designation": rod.1, "modeled": rod_modeled, "name": "ScrewThread"}));
    s
}

#[test]
fn modelled_threads_engage_as_cosmetic_ones_do() {
    // Both modelled, one of the two modelled, and both cosmetic: one answer.
    let cases = [(true, true), (true, false), (false, true), (false, false)];
    let sessions = crate::run_parallel(cases.len(), |idx| {
        let (hole_modeled, rod_modeled) = cases[idx];
        block_and_rod(hole_modeled, rod_modeled, (4.0, "M4x0.7"))
    });
    let replies = crate::run_parallel(cases.len() * 4, |idx| {
        let mut s = sessions[idx / 4].scratch();
        match idx % 4 {
            0 => run(&mut s, "inspect.interference", json!({})),
            1 => run(&mut s, "inspect.clearance", json!({})),
            2 => run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true})),
            _ => run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true, "clearance": 1})),
        }
    });
    for (idx, (hole_modeled, rod_modeled)) in cases.into_iter().enumerate() {
        let why = format!("hole modelled {hole_modeled}, rod modelled {rod_modeled}");
        let (i, c, i_ign, c_ign) = (&replies[idx * 4], &replies[idx * 4 + 1], &replies[idx * 4 + 2], &replies[idx * 4 + 3]);
        assert_eq!(i["count"], 1, "reported as any interference by default ({why}): {i}");
        let engagements = i["thread_engagements"].as_array().unwrap_or_else(|| panic!("{why}: {i}"));
        assert_eq!(engagements.len(), 1, "{why}: {i}");
        let e = &engagements[0];
        assert_eq!((e["a"].as_str(), e["b"].as_str(), e["designation"].as_str()), (Some("Screw"), Some("Block"), Some("M4")), "{why}: {i}");
        let length = e["engagement_length_mm"].as_f64().unwrap();
        assert!((length - 10.0).abs() < 1e-6, "the block's 10 mm ({why}): {i}");
        assert_eq!(c["thread_engagements"], i["thread_engagements"], "both commands classify alike ({why})");

        assert_eq!((i_ign["count"].as_u64(), len(i_ign, "interferences"), len(i_ign, "thread_engagements")), (Some(0), 0, 1), "{why}: {i_ign}");
        assert_eq!((len(c_ign, "overlaps"), len(c_ign, "near"), len(c_ign, "thread_engagements")), (0, 0, 1), "{why}: {c_ign}");
    }
}

#[test]
fn another_modelled_thread_is_still_a_collision() {
    // A modelled M5 rod forced into the modelled M4 tapped hole.
    let s = block_and_rod(true, true, (5.0, "M5x0.8"));
    let (i, c) = std::thread::scope(|scope| {
        let mut s1 = s.scratch();
        let mut s2 = s.scratch();
        let j1 = scope.spawn(move || run(&mut s1, "inspect.interference", json!({"ignore_thread_engagement": true})));
        let j2 = scope.spawn(move || run(&mut s2, "inspect.clearance", json!({"ignore_thread_engagement": true})));
        (j1.join().unwrap(), j2.join().unwrap())
    });
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
}

#[test]
fn a_moved_modelled_screw_takes_its_thread_record_along() {
    // Along the axis the rod stays in its hole: still the engagement, over the block's 10 mm.
    let mut s = block_and_rod(true, true, (4.0, "M4x0.7"));
    run(&mut s, "solid.move", json!({"bodies": ["Screw"], "translate": [0, 0, -5]}));
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "thread_engagements")), (Some(0), 1), "{i}");
    let length = i["thread_engagements"][0]["engagement_length_mm"].as_f64().unwrap();
    assert!((length - 10.0).abs() < 1e-6, "{i}");
    // Off the hole's axis it cuts into the wall: a collision, in both commands.
    run(&mut s, "solid.move", json!({"bodies": ["Screw"], "translate": [1.5, 0, 0]}));
    let (i, c) = std::thread::scope(|scope| {
        let mut s1 = s.scratch();
        let mut s2 = s.scratch();
        let j1 = scope.spawn(move || run(&mut s1, "inspect.interference", json!({"ignore_thread_engagement": true})));
        let j2 = scope.spawn(move || run(&mut s2, "inspect.clearance", json!({"ignore_thread_engagement": true})));
        (j1.join().unwrap(), j2.join().unwrap())
    });
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
}

#[test]
fn a_scaled_modelled_screw_is_no_longer_its_thread() {
    // Twice the size about a point on the axis: an 8 mm rod in the M4 tapped hole.
    let mut s = block_and_rod(true, true, (4.0, "M4x0.7"));
    run(&mut s, "solid.scale", json!({"bodies": ["Screw"], "factor": 2, "origin": [0, 0, 0]}));
    let t = run(&mut s, "model.threads", json!({}));
    let on_screw = t["threads"].as_array().unwrap().iter().filter(|t| t["body"] == "Screw").count();
    assert_eq!(on_screw, 0, "the scaled rod carries no M4 record: {t}");
    let (i, c) = std::thread::scope(|scope| {
        let mut s1 = s.scratch();
        let mut s2 = s.scratch();
        let j1 = scope.spawn(move || run(&mut s1, "inspect.interference", json!({"ignore_thread_engagement": true})));
        let j2 = scope.spawn(move || run(&mut s2, "inspect.clearance", json!({"ignore_thread_engagement": true})));
        (j1.join().unwrap(), j2.join().unwrap())
    });
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
}

#[test]
fn linked_tapped_body_and_its_mirror_report_threads_in_inspect_holes() {
    let dir = std::env::temp_dir().join(format!("sc_30981_linked_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part_path = dir.join("A.sc");

    let mut part = crate::session();
    run(&mut part, "solid.box", json!({"length": 100, "width": 20, "height": 30, "corner": [0, 10, -30], "operation": "new", "body_name": "A"}));
    run(&mut part, "solid.hole", json!({"position": [50, 20, 0], "direction": [0, 0, -1], "thread": "M8", "depth": "20 mm"}));
    run(&mut part, "file.save", json!({"path": part_path.to_string_lossy()}));

    let mut asm = crate::session();
    run(&mut asm, "component.insert_design", json!({"path": part_path.to_string_lossy()}));

    // 1. inspect.holes reports the tapped thread on the linked body.
    let h_linked = run(&mut asm, "inspect.holes", json!({}));
    let linked_holes = h_linked["holes"].as_array().unwrap();
    assert_eq!(linked_holes.len(), 1, "{h_linked}");
    assert_eq!(linked_holes[0]["thread"]["designation"], "M8", "{h_linked}");
    assert_eq!(linked_holes[0]["thread"]["hand"], "right", "{h_linked}");
    assert_eq!(linked_holes[0]["thread"]["modeled"], false, "{h_linked}");

    // 2. Mirror the linked body across XZ: inspect.holes reports the thread on both bodies, with
    //    the mirrored body's geometric left-hand thread preserved.
    let linked_body = linked_holes[0]["body"].as_str().unwrap().to_string();
    run(&mut asm, "solid.mirror", json!({"bodies": [linked_body], "plane": "XZ"}));

    let h_both = run(&mut asm, "inspect.holes", json!({}));
    let both_holes = h_both["holes"].as_array().unwrap();
    assert_eq!(both_holes.len(), 2, "{h_both}");
    let mut hands: Vec<&str> = Vec::new();
    for hole in both_holes {
        assert_eq!(hole["thread"]["designation"], "M8", "{h_both}");
        assert_eq!(hole["thread"]["modeled"], false, "{h_both}");
        hands.push(hole["thread"]["hand"].as_str().unwrap());
    }
    hands.sort_unstable();
    assert_eq!(hands, vec!["left", "right"], "{h_both}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A 10 mm plate with an M6 tapped hole at x = 50, mirrored across x = 25 so that the copy's hole
/// lies on the z axis, and a right-hand M6 cap screw inserted at the origin, its axis along z, in
/// the copy's hole; with `retap`, the copy's hole is tapped M6 right-hand (`solid.thread`) before
/// the screw goes in. Returns the session, the screw's world name and the copy's.
fn screw_in_a_mirrored_plate(retap: bool) -> (Session, String, String) {
    use solidcraft_doc::thread_forms::ThreadHand;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [30, -15, -10], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [50, 0, 0], "direction": [0, 0, -1], "thread": "M6"}));
    let mirrored = run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
    let copy = mirrored["created_bodies"][0].as_str().unwrap_or_else(|| panic!("{mirrored}")).to_string();
    let world = s.world_state().unwrap();
    let tapped = world.threads.iter().find(|t| t.internal && t.body == copy).unwrap();
    // The body mirror's image of a right-hand thread is left-hand (kept so by #30981's review).
    assert_eq!(tapped.hand, ThreadHand::Left, "{tapped:?}");
    let radius = tapped.radius;
    drop(world);
    if retap {
        run(&mut s, "solid.thread", json!({"face": [radius, 0, -5], "designation": "M6", "hand": "right"}));
    }
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
    let world = s.world_state().unwrap();
    let screw = world.threads.iter().find(|t| !t.internal).unwrap();
    assert_eq!(screw.hand, ThreadHand::Right, "{screw:?}");
    let screw = screw.body.clone();
    drop(world);
    (s, screw, copy)
}

#[test]
fn a_screw_in_a_mirrored_tapped_hole_says_the_hand_is_why() {
    let (mut s, screw, copy) = screw_in_a_mirrored_plate(false);
    // Still a collision, with or without `ignore_thread_engagement`: the hand is the reason.
    for p in [json!({}), json!({"ignore_thread_engagement": true})] {
        let i = run(&mut s, "inspect.interference", p.clone());
        assert_eq!((i["count"].as_u64(), len(&i, "interferences")), (Some(1), 1), "{i}");
        assert_eq!(i["interferences"][0]["intent"], "unintended", "{i}");
        assert!(i.get("thread_engagements").is_none(), "{i}");
        let mismatches = i["thread_hand_mismatches"].as_array().unwrap_or_else(|| panic!("{p}: {i}"));
        assert_eq!(mismatches.len(), 1, "{i}");
        let m = &mismatches[0];
        assert_eq!((m["a"].as_str(), m["b"].as_str()), (Some(screw.as_str()), Some(copy.as_str())), "{i}");
        assert!(m["designation"].as_str().unwrap().starts_with("M6"), "{i}");
        assert_eq!((m["screw_hand"].as_str(), m["hole_hand"].as_str()), (Some("right"), Some("left")), "{i}");
        let length = m["overlap_length_mm"].as_f64().unwrap();
        assert!(length > 0.5 && length <= 10.0 + 1e-6, "the threads overlap within the plate's 10 mm: {i}");

        let c = run(&mut s, "inspect.clearance", p);
        assert_eq!(len(&c, "overlaps"), 1, "{c}");
        assert!(c.get("thread_engagements").is_none(), "{c}");
        assert_eq!(c["thread_hand_mismatches"], i["thread_hand_mismatches"], "both commands say it alike");
    }
}

#[test]
fn a_mirrored_hole_tapped_right_hand_again_engages_the_screw() {
    let (mut s, screw, copy) = screw_in_a_mirrored_plate(true);
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "thread_engagements")), (Some(0), 1), "{i}");
    let e = &i["thread_engagements"][0];
    assert_eq!((e["a"].as_str(), e["b"].as_str()), (Some(screw.as_str()), Some(copy.as_str())), "{i}");
    assert!(i.get("thread_hand_mismatches").is_none(), "an engagement is no mismatch: {i}");
    let c = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!((len(&c, "overlaps"), len(&c, "thread_engagements")), (1, 1), "{c}");
    assert!(c.get("thread_hand_mismatches").is_none(), "{c}");
}

/// A plate from z = -10 up to `top`, with a plain `diameter` hole from `base` up `height` at the
/// origin, and an M6 library screw inserted there (its head under side at z = 0, its shank going
/// down): a tapped hole drawn as a drilled one, with no thread declared.
fn plate_with_plain_hole(diameter: f64, top: f64, base: f64, height: f64) -> Session {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"length": 40, "width": 30, "height": top + 10.0, "corner": [-20, -15, -10], "operation": "new", "body_name": "Plate"}),
    );
    run(&mut s, "solid.cylinder", json!({"diameter": diameter, "height": height, "base": [0, 0, base], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
    s
}

/// `thread_from_drill` reads a screw in a plain hole at its thread's tap drill as an assumed thread
/// engagement, naming the hole, the thread it guessed, and the volume and length it rests on;
/// without it the reply is unchanged, and a hole under the thread's minor diameter, or well over
/// its drill, is still an interference.
#[test]
fn thread_from_drill_lists_a_screw_in_a_drill_sized_hole_as_an_assumption() {
    let mut s = plate_with_plain_hole(5.0, 0.0, -10.0, 10.0);
    let plain = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(plain["count"], 1, "a plain hole has no declared thread: {plain}");
    assert!(plain.get("assumed_thread_engagements").is_none(), "{plain}");
    let off = run(&mut s, "inspect.interference", json!({"thread_from_drill": false}));
    assert_eq!(off["count"], 1, "{off}");

    let i = run(&mut s, "inspect.interference", json!({"thread_from_drill": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "interferences")), (Some(0), 0), "{i}");
    let assumed = i["assumed_thread_engagements"].as_array().unwrap();
    assert_eq!(assumed.len(), 1, "{i}");
    let a = &assumed[0];
    assert!(a["assumed_thread"].as_str().unwrap().starts_with("M6"), "{i}");
    assert!((a["hole_diameter_mm"].as_f64().unwrap() - 5.0).abs() < 1e-6, "{i}");
    assert!((a["engagement_length_mm"].as_f64().unwrap() - 10.0).abs() < 1e-3, "{i}");
    let ring = std::f64::consts::FRAC_PI_4 * (36.0 - 25.0) * 10.0;
    assert!((a["volume_mm3"].as_f64().unwrap() - ring).abs() < 0.02 * ring, "{i}");
    let said = a["assumption"].as_str().unwrap();
    assert!(said.contains("assumed, not declared") && said.contains("5.000 mm") && said.contains("drill range"), "{i}");
    assert!(i.get("thread_engagements").is_none(), "an assumption is not a declared engagement: {i}");

    for (diameter, why) in [(4.5, "under the minor diameter: the tap cannot cut it"), (5.5, "well over the drill")] {
        let mut s = plate_with_plain_hole(diameter, 0.0, -10.0, 10.0);
        let i = run(&mut s, "inspect.interference", json!({"thread_from_drill": true}));
        assert_eq!(i["count"], 1, "{why}: {i}");
        assert!(i.get("assumed_thread_engagements").is_none(), "{why}: {i}");
    }
    assert!(s.execute("inspect.interference", &json!({"thread_from_drill": "yes"})).is_err());
}

/// What the plain hole does not explain stays a collision, even with a bore of the drill's size on
/// the axis: a head sunk into the plate, a blind hole too short for the screw, a screw planted in
/// solid with a hole elsewhere on its axis.
#[test]
fn thread_from_drill_keeps_the_collisions_the_hole_does_not_explain() {
    let cases = [
        // The plate rises 1.6 mm above the head's under side: the head is sunk into it.
        ("a sunk head", plate_with_plain_hole(5.0, 1.6, -10.0, 11.6)),
        // The hole ends 3 mm above the shank's end.
        ("a hole too short", plate_with_plain_hole(5.0, 0.0, -7.0, 7.0)),
        // A hole in the plate's lower 2 mm only; the screw runs through solid above it.
        ("a hole elsewhere on the axis", plate_with_plain_hole(5.0, 0.0, -10.0, 2.0)),
    ];
    for (why, mut s) in cases {
        let i = run(&mut s, "inspect.interference", json!({"thread_from_drill": true}));
        assert_eq!(i["count"], 1, "{why}: {i}");
        assert!(i.get("assumed_thread_engagements").is_none(), "{why}: {i}");
    }
}

/// A thread declared in the plate on the screw's axis is no guess; one declared elsewhere on the
/// plate does not turn the option off.
#[test]
fn thread_from_drill_ignores_a_thread_declared_elsewhere_on_the_plate() {
    let mut s = plate_with_plain_hole(5.0, 0.0, -10.0, 10.0);
    run(&mut s, "solid.hole", json!({"position": [15, 0, 0], "direction": [0, 0, -1], "thread": "M6"}));
    let i = run(&mut s, "inspect.interference", json!({"thread_from_drill": true}));
    assert_eq!(len(&i, "assumed_thread_engagements"), 1, "{i}");
    assert_eq!(i["count"], 0, "{i}");
}
