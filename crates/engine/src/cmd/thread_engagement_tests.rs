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
    let mut s = Session::default();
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
    let mut s = Session::default();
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
    let mut s = Session::default();
    for id in ["inspect.clearance", "inspect.interference"] {
        let e = s.execute(id, &json!({"ignore_thread_engagement": "yes"})).unwrap_err().to_string();
        assert!(e.contains("ignore_thread_engagement"), "{id}: {e}");
    }
}
