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
    for (hole_modeled, rod_modeled) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut s = block_and_rod(hole_modeled, rod_modeled, (4.0, "M4x0.7"));
        let why = format!("hole modelled {hole_modeled}, rod modelled {rod_modeled}");
        let i = run(&mut s, "inspect.interference", json!({}));
        assert_eq!(i["count"], 1, "reported as any interference by default ({why}): {i}");
        let engagements = i["thread_engagements"].as_array().unwrap_or_else(|| panic!("{why}: {i}"));
        assert_eq!(engagements.len(), 1, "{why}: {i}");
        let e = &engagements[0];
        assert_eq!((e["a"].as_str(), e["b"].as_str(), e["designation"].as_str()), (Some("Screw"), Some("Block"), Some("M4")), "{why}: {i}");
        let length = e["engagement_length_mm"].as_f64().unwrap();
        assert!((length - 10.0).abs() < 1e-6, "the block's 10 mm ({why}): {i}");
        let c = run(&mut s, "inspect.clearance", json!({}));
        assert_eq!(c["thread_engagements"], i["thread_engagements"], "both commands classify alike ({why})");

        let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
        assert_eq!((i["count"].as_u64(), len(&i, "interferences"), len(&i, "thread_engagements")), (Some(0), 0, 1), "{why}: {i}");
        let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true, "clearance": 1}));
        assert_eq!((len(&c, "overlaps"), len(&c, "near"), len(&c, "thread_engagements")), (0, 0, 1), "{why}: {c}");
    }
}

#[test]
fn another_modelled_thread_is_still_a_collision() {
    // A modelled M5 rod forced into the modelled M4 tapped hole.
    let mut s = block_and_rod(true, true, (5.0, "M5x0.8"));
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true}));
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
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true}));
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
    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!(i["count"], 1, "{i}");
    assert!(i.get("thread_engagements").is_none(), "{i}");
    let c = run(&mut s, "inspect.clearance", json!({"ignore_thread_engagement": true}));
    assert_eq!(len(&c, "overlaps"), 1, "{c}");
    assert!(c.get("thread_engagements").is_none(), "{c}");
}

#[test]
fn linked_tapped_body_and_its_mirror_preserve_threads_in_holes_and_interference() {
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

    // 2. Mirror the linked body across XZ: both holes keep right-hand M8 threads.
    let linked_body = linked_holes[0]["body"].as_str().unwrap().to_string();
    run(&mut asm, "solid.mirror", json!({"bodies": [linked_body], "plane": "XZ"}));

    let h_both = run(&mut asm, "inspect.holes", json!({}));
    let both_holes = h_both["holes"].as_array().unwrap();
    assert_eq!(both_holes.len(), 2, "{h_both}");
    for hole in both_holes {
        assert_eq!(hole["thread"]["designation"], "M8", "{h_both}");
        assert_eq!(hole["thread"]["hand"], "right", "{h_both}");
        assert_eq!(hole["thread"]["modeled"], false, "{h_both}");
    }

    // 3. Seat an M8x16 cap screw in each hole: both are thread engagements, zero interferences.
    for y in [20.0, -20.0] {
        run(&mut asm, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M8", "length": 16}));
        let screw = asm.world_state().unwrap().threads.iter().rev().find(|t| !t.internal).unwrap().body.clone();
        run(&mut asm, "solid.move", json!({"bodies": [screw], "translate": [50.0, y, 0.0]}));
    }
    let i = run(&mut asm, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "interferences"), len(&i, "thread_engagements")), (Some(0), 0, 2), "{i}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mirrored_library_screw_engages_right_hand_tapped_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 60, "height": 20, "corner": [-20, -30, -20], "operation": "new", "body_name": "Beam"}));
    for y in [15.0, -15.0] {
        run(&mut s, "solid.hole", json!({"position": [0.0, y, 0.0], "direction": [0, 0, -1], "thread": "M5", "depth": "16 mm"}));
    }
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16}));
    let screw = s.world_state().unwrap().threads.iter().rev().find(|t| !t.internal).unwrap().body.clone();
    run(&mut s, "solid.move", json!({"bodies": [screw], "translate": [0.0, 15.0, 0.0]}));
    run(&mut s, "solid.mirror", json!({"bodies": [screw], "plane": "XZ"}));

    let i = run(&mut s, "inspect.interference", json!({"ignore_thread_engagement": true}));
    assert_eq!((i["count"].as_u64(), len(&i, "interferences"), len(&i, "thread_engagements")), (Some(0), 0, 2), "{i}");
}
