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
    let all = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10}));
    assert_eq!(all["pairs_tested"], 2, "{all}");
    let named = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": ["BC"]}));
    assert_eq!(named["pairs"].as_array().map(Vec::len), Some(1), "{named}");
    let _ = pair(&named, "BB", "BC");
    let by_occurrence = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": "A"}));
    assert_eq!(by_occurrence["pairs"].as_array().map(Vec::len), Some(1), "{by_occurrence}");
    let _ = pair(&by_occurrence, "BB", "BA");
}

/// A pair in `ignore_after_contact` is not followed after its first contact.
#[test]
fn ignore_after_contact_stops_following_a_pair() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let call = |ignore: Value| json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "ignore_after_contact": ignore});
    let followed = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5}));
    assert_eq!(intervals(pair(&followed, "BB", "BA")), vec![[15.0, 25.0]], "{followed}");
    for ignore in [json!(["BA"]), json!(["BB"]), json!([["BB", "BA"]]), json!([["A", "B"]]), json!("A")] {
        let r = run(&mut s, SWEEP, call(ignore.clone()));
        let p = pair(&r, "BB", "BA");
        assert_eq!(intervals(p), vec![[15.0, 15.0]], "{ignore}: {p}");
        assert_eq!(f(&p["first_contact"]), 15.0, "{ignore}: {p}");
    }
    // A pair that was not listed is followed.
    let r = run(&mut s, SWEEP, call(json!([["BB", "BB"]])));
    assert_eq!(intervals(pair(&r, "BB", "BA")), vec![[15.0, 25.0]], "{r}");
}

/// Driving a slider through its mate: the cubes touch at 0 and overlap below it.
#[test]
fn a_joint_sweep_drives_the_joint_on_a_copy() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let value = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().values[0];
    let before = value(&s);
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.5}));
    assert_eq!(r["steps"], 5, "{r}");
    let p = pair(&r, "BB", "BA");
    assert!(f(&p["min_clearance"]).abs() < 1e-6, "{p}");
    assert_eq!(f(&p["at"]), 0.0, "{p}");
    assert_eq!(intervals(p), vec![[-5.0, -10.0]], "{p}");
    assert!(f(&p["first_contact"]).abs() <= 0.5, "{p}");
    assert_eq!(value(&s), before, "the design's joint was not driven");
    // By id as by name.
    let id = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().id;
    let by_id = run(&mut s, SWEEP, json!({"occurrence": "B", "joint": id, "from": 10, "to": -10, "step": 5}));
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

/// Each pair says where it comes nearest, as `inspect.clearance` does: `BB` slid from 20 to 15 is
/// 5 mm from `BA`'s face at x = 10, `from` on `BB` (a), `to` on `BA` (b). A pair that overlaps
/// where it is nearest has no such points.
#[test]
fn a_pair_says_where_it_comes_nearest() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 5, "step": 5}));
    let p = pair(&r, "BB", "BA");
    assert_eq!(f(&p["at"]), 5.0, "{p}");
    let (from, to) = (point(p, "from"), point(p, "to"));
    assert!((from[0] - 15.0).abs() < 1e-6 && (to[0] - 10.0).abs() < 1e-6, "from is on BB's face and to on BA's: {p}");
    for q in [from, to] {
        assert!((-1e-6..=10.0 + 1e-6).contains(&q[1]) && (-1e-6..=10.0 + 1e-6).contains(&q[2]), "on the faces: {p}");
    }
    let d = ((from[0] - to[0]) * (from[0] - to[0]) + (from[1] - to[1]) * (from[1] - to[1]) + (from[2] - to[2]) * (from[2] - to[2])).sqrt();
    assert!((d - f(&p["min_clearance"])).abs() < 1e-6, "the points are min_clearance apart: {p}");
    // Overlapping at 15, where the least distance (0) is first reached: no points.
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 15}));
    let p = pair(&r, "BB", "BA");
    assert_eq!(f(&p["at"]), 15.0, "{p}");
    assert!(p["from"].is_null() && p["to"].is_null(), "{p}");
}

/// A step that carries `BB` clean through `BA` between two positions, both clear (10 mm), is not
/// reported as a pass: the reply says it only samples, with the floor under the distance.
#[test]
fn a_step_that_jumps_over_a_pair_is_said_to_prove_nothing() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 40, "step": 40}));
    let p = pair(&r, "BB", "BA");
    assert!(p["first_contact"].is_null() && intervals(p).is_empty(), "both positions are clear: {p}");
    assert_eq!(f(&p["min_clearance"]).round(), 10.0, "{p}");
    assert_eq!(f(&p["lower_bound_mm"]), 0.0, "the bodies travel 40 mm between two positions 10 mm apart: {p}");
    let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("no warnings in {r}"));
    assert_eq!(warnings.len(), 1, "{r}");
    let text = warnings[0].as_str().unwrap_or_default();
    assert!(text.contains("`BB`") && text.contains("`BA`") && text.contains("40.00 mm") && text.contains("smaller `step`"), "{text}");
    // With a step that does not skip over it, the contact is found and there is nothing to warn of.
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 40, "step": 5}));
    assert!(r["warnings"].is_null(), "{r}");
    assert!(pair(&r, "BB", "BA")["lower_bound_mm"].is_null(), "a pair in contact has no floor: {r}");
}

/// Moving away: the floor under the distance between two positions is what the travel allows,
/// `(d0 + d1 - step) / 2` at the least: 7.5 for 10 mm and 10 mm apart 5 mm along. It warns only
/// when that floor does not clear the `clearance`.
#[test]
fn the_floor_between_positions_is_what_the_travel_allows() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let call = |clearance: f64| json!({"occurrence": b, "direction": [0, 1, 0], "from": 0, "to": 20, "step": 5, "clearance": clearance});
    let r = run(&mut s, SWEEP, call(0.0));
    let floor = f(&pair(&r, "BB", "BA")["lower_bound_mm"]);
    assert!((floor - 7.5).abs() < 1e-3, "{r}");
    assert!(r["warnings"].is_null(), "{r}");
    let r = run(&mut s, SWEEP, call(7.4));
    assert!(r["warnings"].is_null(), "7.5 clears 7.4: {r}");
    let r = run(&mut s, SWEEP, call(7.6));
    let text = r["warnings"][0].as_str().unwrap_or_default();
    assert!(text.contains("7.50 mm") && text.contains("7.6 mm"), "{r}");
}

/// A hinge: the floor is under the distance the bodies come to between positions, never above it
/// (a sweep in 1 degree steps gives the nearest the pair comes), and a step of a whole turn,
/// which the two poses cannot tell from none, proves nothing.
#[test]
fn a_hinge_sweep_bounds_the_pass_between_positions() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    let coarse = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 40, "step": 20}));
    let fine = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 40, "step": 1}));
    let floor = f(&pair(&coarse, "BB", "BA")["lower_bound_mm"]);
    let nearest = f(&pair(&fine, "BB", "BA")["min_clearance"]);
    assert!(floor > 2.0 && floor <= nearest + 1e-6, "floor {floor}, nearest {nearest}: {coarse}");
    let turn = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 360, "step": 360}));
    assert_eq!(f(&pair(&turn, "BB", "BA")["lower_bound_mm"]), 0.0, "{turn}");
    assert!(turn["warnings"][0].as_str().unwrap_or_default().contains("once round"), "{turn}");
}

/// Positions a pair is ruled out at by its boxes (it is far, and was measured nearer) are not
/// measured, but the floor between positions goes on from the gap of the boxes: `BB` slid away
/// from `BA` 5 mm at a time is measured at the first position only, and its floor is 10 mm.
#[test]
fn positions_ruled_out_by_their_boxes_still_bound_the_floor() {
    let mut s = two_blocks();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 40, "step": 5}));
    assert_eq!(r["measurements"], 1, "the others were ruled out by their boxes: {r}");
    let floor = f(&pair(&r, "BB", "BA")["lower_bound_mm"]);
    assert!((floor - 10.0).abs() < 1e-3, "{r}");
    assert!(r["warnings"].is_null(), "{r}");
}

/// `BB` turns on `Hinge` and `BC`, below it, on `Spin`, which a motion link makes turn 100 times
/// as far: 3.6 degrees of the hinge are a whole turn of `BC`, which stands as it did. The poses
/// at the two positions of that sweep say `BC` did not move; it did, so no floor is told and the
/// reply says the joints are coupled.
fn geared() -> Session {
    let mut s = two_blocks();
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, -14, 0], "body_name": "BC"}));
    let at = |o: u64, x: f64, y: f64| json!({"occurrence": o, "point": [x, y, 0], "z": [0, 0, 1]});
    let (b, c) = (occurrence(&s, "B"), occurrence(&s, "C"));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a, 15.0, 5.0), "b": at(b, 15.0, 5.0), "name": "Hinge"}));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a, 25.0, -9.0), "b": at(c, 25.0, -9.0), "name": "Spin"}));
    run(&mut s, "joint.motion_link", json!({"a": "Hinge", "b": "Spin", "ratio": 100}));
    s
}

#[test]
fn coupled_joints_give_no_floor_between_positions() {
    let mut s = geared();
    let b = occurrence(&s, "B");
    // 4 mm between `BB` and `BC` at both positions (the hinge turns `BB` up, away from `BC`).
    let call = json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 3.6, "step": 3.6, "clearance": 3.9999999});
    let r = run(&mut s, SWEEP, call);
    let p = pair(&r, "BB", "BC");
    assert!(p["first_contact"].is_null() && f(&p["min_clearance"]) > 3.9, "clear at both positions: {p}");
    assert_eq!(f(&p["lower_bound_mm"]), 0.0, "{p}");
    let text = r["warnings"][0].as_str().unwrap_or_default();
    assert!(text.contains("`BB`") && text.contains("`BC`") && text.contains("coupled"), "{r}");
}
