use std::f64::consts::SQRT_2;

use serde_json::{Value, json};

use crate::Session;
use crate::schema::ParamCheck;

const SWEEP: &str = "inspect.sweep_clearance";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

/// A component with one 10 mm cube, `body` named, its corner at `x`.
fn block(s: &mut Session, component: &str, body: &str, x: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
}

/// Cubes `BA` (x 0 to 10, grounded: the first part) and `BB` (x 20 to 30), in components A and B.
fn two_blocks() -> Session {
    let mut s = crate::session();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 20.0);
    s
}

/// The two blocks joined by a slider `Rail`: at value 0 their faces touch, at 10 `BB` is where
/// `two_blocks` has it.
fn slider() -> Session {
    let mut s = two_blocks();
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    s
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// The entry of `r["pairs"]` for the moving body `a` and the other `b`.
fn pair<'a>(r: &'a Value, a: &str, b: &str) -> &'a Value {
    r["pairs"].as_array().and_then(|list| list.iter().find(|p| p["a"] == a && p["b"] == b)).unwrap_or_else(|| panic!("no pair {a}, {b} in {r}"))
}

fn intervals(p: &Value) -> Vec<[f64; 2]> {
    p["overlap_intervals"].as_array().map(|list| list.iter().map(|i| [f(&i[0]), f(&i[1])]).collect()).unwrap_or_default()
}

/// `BB` slid toward `BA` and through it: the gap closes (10, 5, 0), they overlap at 15, 20 and
/// 25 and touch again at 30. The first contact is refined to the tolerance.
#[test]
fn a_block_slid_into_another_makes_contact_where_the_gap_closes() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let before = s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>();
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "contact_tolerance": 0.25}));
    assert_eq!(r["steps"], 7, "{r}");
    assert_eq!((r["pairs_tested"].as_u64(), r["pairs_culled"].as_u64()), (Some(1), Some(0)), "{r}");
    assert!(f(&r["elapsed_ms"]) >= 0.0, "{r}");
    let p = pair(&r, "BB", "BA");
    assert!(f(&p["min_clearance"]).abs() < 1e-6, "{p}");
    assert!((f(&p["at"]) - 10.0).abs() < 1e-9, "{p}");
    assert_eq!(intervals(p), vec![[15.0, 25.0]], "{p}");
    assert!((f(&p["first_contact"]) - 10.0).abs() <= 0.25, "{p}");
    // Nothing of the design was moved.
    assert_eq!(before, s.doc.occurrences.iter().map(|o| o.transform).collect::<Vec<_>>());
}

/// Without a `contact_tolerance` the first contact is the first position tried in contact.
#[test]
fn the_first_contact_is_the_first_position_without_a_tolerance() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5}));
    assert_eq!(f(&pair(&r, "BB", "BA")["first_contact"]), 15.0, "{r}");
}

/// A sweep that only touches reports its least distance and where: the gap closes (10, 5) and
/// the faces meet at 10 without a shared volume, so there is no contact.
#[test]
fn a_sweep_without_overlap_reports_the_least_clearance_and_where() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 10, "step": 5, "contact_tolerance": 0.1}));
    let p = pair(&r, "BB", "BA");
    assert!(f(&p["min_clearance"]).abs() < 1e-6, "{p}");
    assert_eq!(f(&p["at"]), 10.0, "{p}");
    assert!(intervals(p).is_empty(), "{p}");
    assert!(p["first_contact"].is_null(), "{p}");
}

/// With a `clearance`, a pair closer than it is in contact, as in `inspect.clearance`: 10 mm
/// apart at 0, 5 and 10, then 11.2 mm and 14.1 mm.
#[test]
fn a_clearance_makes_close_positions_count_as_contact() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [0, 1, 0], "from": 0, "to": 20, "step": 5, "clearance": 12}));
    let p = pair(&r, "BB", "BA");
    assert_eq!(intervals(p), vec![[0.0, 15.0]], "{p}");
    assert_eq!(f(&p["first_contact"]), 0.0, "{p}");
}

/// A body whose box stays clear of the sweep's is not tested at all.
#[test]
fn a_far_body_is_culled_from_the_sweep() {
    let mut s = two_blocks();
    block(&mut s, "F", "BF", 1000.0);
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 10}));
    assert_eq!((r["pairs_tested"].as_u64(), r["pairs_culled"].as_u64()), (Some(1), Some(1)), "{r}");
    assert_eq!(r["pairs"].as_array().map(Vec::len), Some(1), "{r}");
    // Sweeping toward it tests it instead, and leaves out the block behind.
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 980, "step": 490}));
    assert_eq!((r["pairs_tested"].as_u64(), r["pairs_culled"].as_u64()), (Some(1), Some(1)), "{r}");
    assert_eq!(f(&pair(&r, "BB", "BF")["first_contact"]), 980.0, "the cubes overlap once BB has moved past 970 mm: {r}");
}

/// `against` names bodies or occurrences, and limits the pairs.
#[test]
fn against_limits_the_pairs_to_bodies_and_occurrences() {
    let mut s = two_blocks();
    block(&mut s, "C", "BC", -40.0);
    let b = occurrence(&s, "B");
    let calls = [
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": ["BC"]}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": "A"}),
    ];
    let results = crate::run_parallel(calls.len(), |i| {
        let mut s_run = s.scratch();
        run(&mut s_run, SWEEP, calls[i].clone())
    });
    assert_eq!(results[0]["pairs_tested"], 2, "{}", results[0]);
    assert_eq!(results[1]["pairs"].as_array().map(Vec::len), Some(1), "{}", results[1]);
    let _ = pair(&results[1], "BB", "BC");
    assert_eq!(results[2]["pairs"].as_array().map(Vec::len), Some(1), "{}", results[2]);
    let _ = pair(&results[2], "BB", "BA");
}

/// `bodies` limits the moving side to some bodies of the occurrence: the others still move with it,
/// but are neither checked nor taken as what it is checked against.
#[test]
fn bodies_limits_the_moving_side_to_some_bodies_of_the_occurrence() {
    let mut s = two_blocks();
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 20, 0], "body_name": "BX"}));
    let b = occurrence(&s, "B");
    let call = |bodies: Option<Value>| {
        let mut p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "clearance": 15});
        if let Some(bodies) = bodies {
            p["bodies"] = bodies;
        }
        p
    };
    let moving = |r: &Value| -> Vec<String> {
        let mut names: Vec<String> = r["pairs"].as_array().unwrap().iter().map(|p| p["a"].as_str().unwrap().to_string()).collect();
        names.sort();
        names.dedup();
        names
    };
    let call_args = [None, Some(json!(["BB"])), Some(json!("B"))];
    let results = crate::run_parallel(call_args.len(), |i| {
        let mut s_run = s.scratch();
        run(&mut s_run, SWEEP, call(call_args[i].clone()))
    });
    let (all, some, by_occurrence) = (&results[0], &results[1], &results[2]);
    assert_eq!(moving(all), ["BB", "BX"], "{all}");
    assert_eq!(moving(some), ["BB"], "{some}");
    assert_eq!(some["not_checked"], json!(["BX"]), "the body left out is named: {some}");
    assert!(all.get("not_checked").is_none(), "nothing left out: {all}");
    assert_eq!(some["pairs"].as_array().map(Vec::len), Some(1), "BX is not a body BB is checked against: {some}");
    assert_eq!(f(&pair(some, "BB", "BA")["min_clearance"]), f(&pair(all, "BB", "BA")["min_clearance"]), "{some}");
    assert_eq!(moving(by_occurrence), ["BB", "BX"], "{by_occurrence}");
    // A body of another occurrence, or none at all, is refused.
    for bodies in [json!(["BA"]), json!(["Nope"]), json!([1]), json!([])] {
        assert!(s.execute(SWEEP, &call(Some(bodies.clone()))).is_err(), "{bodies}");
    }
}

/// A pair in `ignore_after_contact` is not followed after its first contact.
#[test]
fn ignore_after_contact_stops_following_a_pair() {
    let s = two_blocks();
    let b = occurrence(&s, "B");
    let call = |ignore: Value| json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "ignore_after_contact": ignore});
    let ignores = [
        (None, vec![[15.0, 25.0]], None),
        (Some(json!(["BA"])), vec![[15.0, 15.0]], Some(15.0)),
        (Some(json!(["BB"])), vec![[15.0, 15.0]], Some(15.0)),
        (Some(json!([["BB", "BA"]])), vec![[15.0, 15.0]], Some(15.0)),
        (Some(json!([["A", "B"]])), vec![[15.0, 15.0]], Some(15.0)),
        (Some(json!("A")), vec![[15.0, 15.0]], Some(15.0)),
        (Some(json!([["BB", "BB"]])), vec![[15.0, 25.0]], None),
    ];
    crate::run_parallel(ignores.len(), |i| {
        let (ignore, want_intervals, want_first) = &ignores[i];
        let mut s_run = s.scratch();
        let params = match ignore {
            Some(v) => call(v.clone()),
            None => json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5}),
        };
        let r = run(&mut s_run, SWEEP, params);
        let p = pair(&r, "BB", "BA");
        assert_eq!(&intervals(p), want_intervals, "{ignore:?}: {p}");
        if let Some(first) = want_first {
            assert_eq!(f(&p["first_contact"]), *first, "{ignore:?}: {p}");
        }
    });
}

/// Driving a slider through its mate: the cubes touch at 0 and overlap below it.
#[test]
fn a_joint_sweep_drives_the_joint_on_a_copy() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let value = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().values[0];
    let before = value(&s);
    let id = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().id;
    let (r, by_id) = std::thread::scope(|scope| {
        let mut s_id = s.scratch();
        let h = scope.spawn(move || run(&mut s_id, SWEEP, json!({"occurrence": "B", "joint": id, "from": 10, "to": -10, "step": 5})));
        let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.5}));
        (r, h.join().unwrap())
    });
    assert_eq!(r["steps"], 5, "{r}");
    let p = pair(&r, "BB", "BA");
    assert!(f(&p["min_clearance"]).abs() < 1e-6, "{p}");
    assert_eq!(f(&p["at"]), 0.0, "{p}");
    assert_eq!(intervals(p), vec![[-5.0, -10.0]], "{p}");
    assert!(f(&p["first_contact"]).abs() <= 0.5, "{p}");
    assert_eq!(value(&s), before, "the design's joint was not driven");
    // By id as by name.
    assert_eq!(intervals(pair(&by_id, "BB", "BA")), vec![[-5.0, -10.0]], "{by_id}");
}

/// The contract takes every key of a good call in strict mode.
#[test]
fn a_full_call_passes_the_strict_contract() {
    let mut s = two_blocks();
    s.param_check = ParamCheck::Strict;
    let b = occurrence(&s, "B");
    let r = run(
        &mut s,
        SWEEP,
        json!({
            "occurrence": b, "direction": {"x": -1, "y": 0, "z": 0}, "from": 0, "to": 30, "step": 10, "against": ["BA"], "clearance": 1,
            "contact_tolerance": 1, "ignore_after_contact": ["BA", ["BB", "BA"]]
        }),
    );
    assert_eq!(r["pairs_tested"], 1, "{r}");
    assert!(s.execute(SWEEP, &json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "nope": 1})).is_err());
}

#[test]
fn bad_calls_are_refused() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let ok = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5});
    let with = |k: &str, v: Value| {
        let mut p = ok.clone();
        p[k] = v;
        p
    };
    let without = |k: &str| {
        let mut p = ok.clone();
        p.as_object_mut().unwrap().remove(k);
        p
    };
    let cases = [
        ("a step of 0", with("step", json!(0))),
        ("a negative step", with("step", json!(-5))),
        ("a step that is not a number", with("step", json!("5"))),
        ("no step", without("step")),
        ("no from", without("from")),
        ("no to", without("to")),
        ("a from that is not finite", with("from", json!(1e30))),
        ("more positions than a sweep takes", with("step", json!(0.001))),
        ("no occurrence", without("occurrence")),
        ("an unknown occurrence", with("occurrence", json!("Nope"))),
        ("the root", with("occurrence", json!(0))),
        ("neither direction nor joint", without("direction")),
        ("both direction and joint", with("joint", json!("Rail"))),
        ("a zero direction", with("direction", json!([0, 0, 0]))),
        ("a direction that is not a vector", with("direction", json!("x"))),
        ("an unknown against", with("against", json!(["Nope"]))),
        ("an against that is not names", with("against", json!([1]))),
        ("a bodies list with a body that is not the occurrence's", with("bodies", json!(["BA"]))),
        ("a negative clearance", with("clearance", json!(-1))),
        ("a clearance past the largest", with("clearance", json!(2e6))),
        ("a contact tolerance of 0", with("contact_tolerance", json!(0))),
        ("an ignore that is not a list of names", with("ignore_after_contact", json!([1]))),
        ("an ignore pair of three", with("ignore_after_contact", json!([["BA", "BB", "BA"]]))),
        ("an unknown ignored body", with("ignore_after_contact", json!(["Nope"]))),
    ];
    for (why, p) in cases {
        assert!(s.execute(SWEEP, &p).is_err(), "{why}: {p}");
    }
    let joint = json!({"occurrence": b, "joint": "Rail", "from": 0, "to": 5, "step": 5});
    run(&mut s, SWEEP, joint.clone());
    let mut unknown = joint.clone();
    unknown["joint"] = json!("Nope");
    assert!(s.execute(SWEEP, &unknown).is_err(), "an unknown joint");
}

/// The two blocks, `BB` turning on a revolute `Hinge` about the vertical line `x = 15, y = 5`
/// midway between them; `BA` stays put.
fn hinge() -> Session {
    let mut s = two_blocks();
    let (a, b) = (occurrence(&s, "A"), occurrence(&s, "B"));
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    let at = |o: u64| json!({"occurrence": o, "point": [15, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": "Hinge"}));
    s
}

fn point(p: &Value, k: &str) -> [f64; 3] {
    [f(&p[k][0]), f(&p[k][1]), f(&p[k][2])]
}

/// Each pair says where it comes nearest, as `inspect.clearance` does. `BB` slid 15 mm along
/// (-1, 1, 0) ends at x 9.393 to 19.393, y 10.607 to 20.607 (15 / sqrt 2 = 10.607 each way): its
/// bottom face is 0.607 mm above `BA`'s top face at y = 10 where they overlap in x (9.393 to 10).
/// The swept boxes cross, so the pair is tested, though the cubes never touch. `from` is on
/// `BB` (a), `to` on `BA` (b). A pair that overlaps where it is nearest has no such points.
#[test]
fn a_pair_says_where_it_comes_nearest() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 1, 0], "from": 0, "to": 15, "step": 15}));
    let p = pair(&r, "BB", "BA");
    assert_eq!(f(&p["at"]), 15.0, "{p}");
    let want = 15.0 / SQRT_2 - 10.0;
    assert!((f(&p["min_clearance"]) - want).abs() < 1e-6, "{p}");
    let (from, to) = (point(p, "from"), point(p, "to"));
    assert!((from[1] - 15.0 / SQRT_2).abs() < 1e-6 && (to[1] - 10.0).abs() < 1e-6, "from is on BB's bottom face and to on BA's top face: {p}");
    let shared_x = (20.0 - 15.0 / SQRT_2 - 1e-6)..=(10.0 + 1e-6);
    assert!(shared_x.contains(&from[0]) && (from[0] - to[0]).abs() < 1e-6, "{p}");
    assert!((-1e-6..=10.0 + 1e-6).contains(&from[2]) && (from[2] - to[2]).abs() < 1e-6, "{p}");
    // Overlapping at 15, where the least distance (0) is first reached: no points.
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 15}));
    let p = pair(&r, "BB", "BA");
    assert_eq!(f(&p["at"]), 15.0, "{p}");
    assert!(p["from"].is_null() && p["to"].is_null(), "{p}");
}

/// The reply says what was measured: only the positions tried, in the unit of the sweep.
#[test]
fn the_reply_says_only_the_positions_tried_were_measured() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 40, "step": 20}));
    let text = r["sampling"].as_str().unwrap_or_default();
    assert!(text.contains("3 positions") && text.contains("20 degrees") && text.contains("not ruled out"), "{r}");
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 10, "step": 5}));
    assert!(r["sampling"].as_str().unwrap_or_default().contains("5 mm"), "{r}");
}

/// The hinged blocks, and a second pair of cubes, `BC` (x 40 to 50) and `BD` (x 60 to 70), on a
/// revolute `Loose` about the vertical line `x = 55, y = 5`: nothing joins C or D to the grounded A.
fn hinge_beside_a_loose_one() -> Session {
    let mut s = hinge();
    block(&mut s, "C", "BC", 40.0);
    block(&mut s, "D", "BD", 60.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    let at = |o: u64| json!({"occurrence": o, "point": [55, 5, 0], "z": [0, 0, 1]});
    let (c, d) = (occurrence(&s, "C"), occurrence(&s, "D"));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(c), "b": at(d), "name": "Loose"}));
    s
}

/// A joint that can move nothing reaches no position, so none is reported as measured: the sweep
/// is refused with the reason `joint.drive` gives, also for a single position and for the value
/// the joint has. It used to answer the same clearances at every angle.
#[test]
fn a_joint_that_moves_nothing_is_refused_with_the_reason_joint_drive_gives() {
    let mut s = hinge_beside_a_loose_one();
    let sweep = |joint: &str, from: f64, to: f64| json!({"occurrence": "D", "joint": joint, "from": from, "to": to, "step": 15, "clearance": 100});
    let driven = run(&mut s, "joint.drive", json!({"joint": "Loose", "value": 30}));
    assert_eq!(driven["moved"], false, "{driven}");
    let why = driven["reason"].as_str().unwrap();
    assert!(why.contains("C:1 is not connected to anything grounded"), "{driven}");
    for (from, to) in [(-8.0, -8.0), (0.0, 0.0), (9.0, 9.0), (0.0, 30.0)] {
        let refused = s.execute(SWEEP, &sweep("Loose", from, to)).unwrap_err().to_string();
        assert!(refused.contains(why), "{from} to {to}: {refused}");
    }
    // Joined to the grounded block, the same joint turns and the clearances follow.
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "A", "b": "C", "name": "Mount"}));
    let mut seen = Vec::new();
    for x in [0.0, 45.0, 90.0] {
        let r = run(&mut s, SWEEP, sweep("Loose", x, x));
        seen.push(f(&pair(&r, "BD", "BA")["min_clearance"]));
    }
    assert!(seen.windows(2).all(|w| (w[0] - w[1]).abs() > 0.5), "{seen:?}");
    // Suppressed, it moves nothing again.
    run(&mut s, "joint.edit", json!({"joint": "Loose", "suppressed": true}));
    let refused = s.execute(SWEEP, &sweep("Loose", 0.0, 30.0)).unwrap_err().to_string();
    assert!(refused.contains("Loose is suppressed"), "{refused}");
}

/// Two joints in a motion link, each on a chain of its own that nothing grounded reaches:
/// `joint.drive` moves nothing and gives no reason, and the sweep is still refused past the value
/// the joint has.
#[test]
fn a_linked_joint_that_moves_nothing_is_refused_past_its_value() {
    let mut s = hinge_beside_a_loose_one();
    block(&mut s, "E", "BE", 80.0);
    block(&mut s, "F", "BF", 100.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    let at = |o: u64| json!({"occurrence": o, "point": [95, 5, 0], "z": [0, 0, 1]});
    let (e, f) = (occurrence(&s, "E"), occurrence(&s, "F"));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(e), "b": at(f), "name": "Follower"}));
    run(&mut s, "joint.motion_link", json!({"a": "Loose", "b": "Follower", "ratio": 1}));
    let sweep = |to: f64| json!({"occurrence": "D", "joint": "Loose", "from": 0, "to": to, "step": 15, "clearance": 100});
    for to in [0.0, 30.0] {
        let refused = s.execute(SWEEP, &sweep(to)).unwrap_err().to_string();
        assert!(refused.contains("moves nothing"), "to {to}: {refused}");
    }
}

/// A whole turn brings the part back where it is: the position was reached, though the drive to it
/// moved nothing.
#[test]
fn a_whole_turn_is_swept_to_its_end() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": -360, "to": 360, "step": 90}));
    assert_eq!(r["steps"], 9, "{r}");
}

/// A suppressed driver linked to a grounded joint with ratio 2 reaches a full turn of the follower
/// at 180 degrees: probing further moves the grounded joint, so the endpoint counts as reached.
#[test]
fn a_full_turn_through_a_motion_link_is_swept_to_its_end() {
    let mut s = hinge_beside_a_loose_one();
    run(&mut s, "joint.edit", json!({"joint": "Loose", "suppressed": true}));
    run(&mut s, "joint.motion_link", json!({"a": "Loose", "b": "Hinge", "ratio": 2}));
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Loose", "from": 0, "to": 180, "step": 90}));
    assert_eq!(r["steps"], 3, "{r}");
}
