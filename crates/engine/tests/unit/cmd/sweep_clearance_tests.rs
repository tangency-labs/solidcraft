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
    let all = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10}));
    assert_eq!(all["pairs_tested"], 2, "{all}");
    let named = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": ["BC"]}));
    assert_eq!(named["pairs"].as_array().map(Vec::len), Some(1), "{named}");
    let _ = pair(&named, "BB", "BC");
    let by_occurrence = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "against": "A"}));
    assert_eq!(by_occurrence["pairs"].as_array().map(Vec::len), Some(1), "{by_occurrence}");
    let _ = pair(&by_occurrence, "BB", "BA");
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
    let all = run(&mut s, SWEEP, call(None));
    assert_eq!(moving(&all), ["BB", "BX"], "{all}");
    let some = run(&mut s, SWEEP, call(Some(json!(["BB"]))));
    assert_eq!(moving(&some), ["BB"], "{some}");
    assert_eq!(some["not_checked"], json!(["BX"]), "the body left out is named: {some}");
    assert!(all.get("not_checked").is_none(), "nothing left out: {all}");
    assert_eq!(some["pairs"].as_array().map(Vec::len), Some(1), "BX is not a body BB is checked against: {some}");
    assert_eq!(f(&pair(&some, "BB", "BA")["min_clearance"]), f(&pair(&all, "BB", "BA")["min_clearance"]), "{some}");
    let by_occurrence = run(&mut s, SWEEP, call(Some(json!("B"))));
    assert_eq!(moving(&by_occurrence), ["BB", "BX"], "{by_occurrence}");
    // A body of another occurrence, or none at all, is refused.
    for bodies in [json!(["BA"]), json!(["Nope"]), json!([1]), json!([])] {
        assert!(s.execute(SWEEP, &call(Some(bodies.clone()))).is_err(), "{bodies}");
    }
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
        ("a bodies list with a body that is not the occurrence's", with("bodies", json!(["BA"]))),
        ("a negative clearance", with("clearance", json!(-1))),
        ("a clearance past the largest", with("clearance", json!(2e6))),
        ("a contact tolerance of 0", with("contact_tolerance", json!(0))),
        ("a gap tolerance of 0", with("gap_tolerance", json!(0))),
        ("a gap tolerance finer than a gap is measured", with("gap_tolerance", json!(1e-6))),
        ("a gap tolerance that is not a number", with("gap_tolerance", json!("0.01"))),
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

/// A 10 mm cube `Block` on the origin in the component `Carriage`, and a post of radius 5 about
/// (53, 18), `Post`. Slid 100 mm along x the cube passes the post 18 - 10 - 5 = 3 mm away, while
/// the post's axis is beside its top side: from 43 (53 less the cube's 10) to 53.
fn carriage_past_a_post() -> Session {
    let mut s = crate::session();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Column"}));
    run(&mut s, "solid.cylinder", json!({"base": [53, 18, 0], "radius": 5, "height": 10, "body_name": "Post"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    s
}

/// The post's slide, `step` apart, with `more` parameters.
fn past_the_post(s: &mut Session, step: f64, more: Value) -> Value {
    let mut p = json!({"occurrence": occurrence(s, "Carriage"), "direction": [1, 0, 0], "from": 0, "to": 100, "step": step});
    for (k, v) in more.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    run(s, SWEEP, p)
}

fn stretches(p: &Value) -> Vec<[f64; 2]> {
    p["too_close"].as_array().map(|list| list.iter().map(|i| [f(&i[0]), f(&i[1])]).collect()).unwrap_or_else(|| panic!("no too_close in {p}"))
}

/// `got` holds the stretch `want` and is at most `tol` longer at each end.
fn encloses(got: [f64; 2], want: [f64; 2], tol: f64) -> bool {
    let way = if want[1] >= want[0] { 1.0 } else { -1.0 };
    let (before, after) = ((want[0] - got[0]) * way, (got[1] - want[1]) * way);
    (-1e-6..=tol + 1e-6).contains(&before) && (-1e-6..=tol + 1e-6).contains(&after)
}

/// #39282: the least gap of a slide is 3 mm whatever the step. At positions 30 mm apart alone the
/// nearest is 60, where the cube's corner (60, 10) is √(7² + 8²) - 5 = 5.63 mm from the post.
/// The cube is within 4 mm of it while its side is within √(9² - 8²) = 4.123 of the post's axis:
/// from 53 - 4.123 - 10 = 38.877 to 53 + 4.123 = 57.123. The design is not changed.
#[test]
fn a_gap_tolerance_finds_the_least_gap_between_the_positions() {
    let mut s = carriage_past_a_post();
    let before = s.doc.to_json();
    let sampled = past_the_post(&mut s, 30.0, json!({"clearance": 20}));
    let p = pair(&sampled, "Block", "Post");
    assert!((f(&p["min_clearance"]) - (113.0_f64.sqrt() - 5.0)).abs() < 1e-6 && f(&p["at"]) == 60.0, "{p}");
    let half = 17.0_f64.sqrt();
    for step in [30.0, 10.0, 1.0, 200.0] {
        let r = past_the_post(&mut s, step, json!({"clearance": 4, "gap_tolerance": 0.01}));
        let p = pair(&r, "Block", "Post");
        assert!((f(&p["min_clearance"]) - 3.0).abs() < 1e-6, "step {step}: {p}");
        assert!((f(&p["min_clearance_at_least"]) - 3.0).abs() <= 0.01 && f(&p["min_clearance_at_least"]) <= 3.0 + 1e-6, "step {step}: {p}");
        assert!((f(&p["at"]) - 43.0).abs() <= 0.02, "the first of the positions 3 mm away, step {step}: {p}");
        let close = stretches(p);
        assert!(close.len() == 1 && encloses(close[0], [53.0 - half - 10.0, 53.0 + half], 0.01), "step {step}: {p}");
        assert_eq!((&r["certain"], &p["certain"], &r["unchecked"]), (&json!(true), &json!(true), &json!([])), "step {step}: {r}");
        assert!(["exact", "uncertain", "min_clearance_at_most"].iter().all(|k| p.get(*k).is_none()), "step {step}: {p}");
        let runs = intervals(p);
        assert!(runs.len() == 1 && (f(&p["first_contact"]) - 38.877).abs() <= 0.02, "the runs and the first contact know it too: {p}");
    }
    assert_eq!(before, s.doc.to_json(), "the design is not changed");
}

/// Without `gap_tolerance` the reply says what it always said, no more: these keys and this note.
#[test]
fn without_a_gap_tolerance_the_reply_has_nothing_new() {
    let mut s = carriage_past_a_post();
    let r = past_the_post(&mut s, 30.0, json!({"clearance": 20}));
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
    let set = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(keys(&r), set(&["pairs", "steps", "pairs_tested", "pairs_culled", "measurements", "elapsed_ms", "sampling"]), "{r}");
    let pair_keys = ["a", "b", "min_clearance", "at", "from", "to", "overlap_intervals", "first_contact", "unchecked_steps"];
    assert_eq!(keys(&r["pairs"][0]), set(&pair_keys), "{r}");
    let note = "Measured only at the 5 positions tried, at most 30 mm apart: a closer pass between two positions is not ruled out.";
    assert_eq!(r["sampling"], note);
    assert_eq!(past_the_post(&mut s, 30.0, json!({"clearance": 20, "gap_tolerance": null}))["pairs"], r["pairs"]);
}

/// With a clearance of 0 nothing is too close, and the pair's boxes never meet: its least gap is
/// given all the same, when it is asked for. Without `gap_tolerance` there is no pair, as before.
#[test]
fn the_least_gap_is_given_without_a_clearance() {
    let mut s = carriage_past_a_post();
    assert_eq!(past_the_post(&mut s, 10.0, json!({}))["pairs"], json!([]));
    let r = past_the_post(&mut s, 30.0, json!({"gap_tolerance": 0.01}));
    let p = pair(&r, "Block", "Post");
    assert!((f(&p["min_clearance"]) - 3.0).abs() < 1e-6, "{p}");
    assert_eq!((stretches(p).len(), &p["first_contact"], &r["certain"]), (0, &json!(null), &json!(true)), "{r}");
}

/// A 0.5 mm slat slid past a 0.5 mm plate at x 33 to 33.5 is in it from 32.5 to 33.5 only: at
/// positions 10 mm apart they never meet, 2.5 mm being the nearest (30, where the slat ends at
/// 30.5).
#[test]
fn a_thin_plate_between_two_positions_is_found() {
    let mut s = crate::session();
    for (component, body, x) in [("Slats", "Slat", 0.0), ("Plates", "Plate", 33.0)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": component}));
        run(&mut s, "solid.box", json!({"length": 0.5, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    let o = occurrence(&s, "Slats");
    let mut call = json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 10});
    let r = run(&mut s, SWEEP, call.clone());
    let p = pair(&r, "Slat", "Plate");
    assert!((f(&p["min_clearance"]) - 2.5).abs() < 1e-6 && p["first_contact"].is_null(), "not seen at the positions alone: {p}");
    call["gap_tolerance"] = json!(0.01);
    for (from, to, met) in [(0.0, 100.0, [32.5, 33.5]), (100.0, 0.0, [33.5, 32.5])] {
        (call["from"], call["to"]) = (json!(from), json!(to));
        let r = run(&mut s, SWEEP, call.clone());
        let p = pair(&r, "Slat", "Plate");
        assert_eq!((f(&p["min_clearance"]), f(&p["min_clearance_at_least"])), (0.0, 0.0), "{p}");
        let close = stretches(p);
        assert!(close.len() == 1 && encloses(close[0], met, 0.01), "from {from}: {p}");
        assert!((f(&p["at"]) - met[0]).abs() <= 0.02 && (f(&p["first_contact"]) - met[0]).abs() <= 0.02, "{p}");
        assert_eq!(r["certain"], true, "{r}");
    }
    // Not followed past its first contact, the pair's stretch ends there.
    (call["from"], call["to"], call["ignore_after_contact"]) = (json!(0), json!(100), json!(["Plate"]));
    let r = run(&mut s, SWEEP, call);
    let close = stretches(pair(&r, "Slat", "Plate"));
    assert!(close.len() == 1 && (close[0][0] - 32.5).abs() <= 0.01 && (close[0][1] - 32.5).abs() <= 0.01, "{r}");
}

/// A cube that slides along another's face touches it all the way: the gap is 0, and the boxes
/// show that the two share no volume, so the pair is settled without following it 0.01 mm at a
/// time. `BA` ends at x = 10 and `BB` starts there.
#[test]
fn parts_that_slide_on_each_other_are_not_too_close_without_a_clearance() {
    let mut s = crate::session();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 10.0);
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [0, 1, 0], "from": -30, "to": 30, "step": 7, "gap_tolerance": 0.01}));
    let p = pair(&r, "BB", "BA");
    assert_eq!((f(&p["min_clearance"]), stretches(p).len(), &r["certain"]), (0.0, 0, &json!(true)), "{r}");
    assert!((f(&p["at"]) + 10.0).abs() <= 0.02, "they first meet at -10, corner on corner: {p}");
    assert!(r["measurements"].as_u64().unwrap() < 100, "{r}");
}

/// A cube of 0.1 mm goes 1 mm through `Block` (0 to 10 each way): they share its 0.001 mm³ all
/// the way, which `inspect.clearance` calls a contact, and so does the sweep without
/// `gap_tolerance`. Followed, it is too close from end to end. Slid along the top of `Block`
/// (z = 10) it only touches it.
#[test]
fn a_small_part_inside_another_is_too_close_and_one_that_slides_on_it_is_not() {
    for (z, close) in [(5, vec![[0.0, 1.0]]), (10, vec![])] {
        let mut s = crate::session();
        block(&mut s, "Blocks", "Block", 0.0);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Grains"}));
        run(&mut s, "solid.box", json!({"length": 0.1, "width": 0.1, "height": 0.1, "corner": [4, 5, z], "body_name": "Grain"}));
        let mut call = json!({"occurrence": occurrence(&s, "Grains"), "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1});
        let r = run(&mut s, SWEEP, call.clone());
        let p = pair(&r, "Grain", "Block");
        assert_eq!((f(&p["min_clearance"]), intervals(p).len()), (0.0, 0), "z {z}, as it was: {r}");
        call["gap_tolerance"] = json!(0.1);
        let r = run(&mut s, SWEEP, call);
        let p = pair(&r, "Grain", "Block");
        assert_eq!((f(&p["min_clearance"]), stretches(p), intervals(p)), (0.0, close.clone(), close), "z {z}: {r}");
        assert_eq!((&p["certain"], &r["certain"], &r["unchecked"]), (&json!(true), &json!(true), &json!([])), "z {z}: {r}");
    }
}

/// A slab pressed 0.00003 mm into the top of `Block` (z = 10) and slid along it touches it, the two
/// being known to 0.000042 mm together. With a foot of 0.09 mm square that goes 0.09 mm down into
/// `Block` it does not: the layer of 8 by 10 mm has 0.0024 mm³ and the foot 0.0007, with a surface of
/// 160 mm² together, which is no more than half of 160 · 0.000042 = 0.0067. Below the slab the foot
/// hangs on the layer: one piece, not shown to be a touch. On an arm beside the slab it is a piece
/// of its own, and an overlap.
#[test]
fn a_wide_thin_layer_does_not_hide_a_foot() {
    for (foot, certain, close) in [(None, true, vec![]), (Some(4), false, vec![[0.0, 1.0]]), (Some(9), true, vec![[0.0, 1.0]])] {
        let mut s = crate::session();
        block(&mut s, "Blocks", "Block", 0.0);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Slabs"}));
        let slab = json!({"length": 8, "width": 10, "height": 2, "corner": [0, 0, 10.0 - 0.00003], "body_name": "Slab"});
        run(&mut s, "solid.box", slab);
        let arm = json!({"length": 3, "width": 10, "height": 0.5, "corner": [7, 0, 11], "operation": "join", "targets": ["Slab"]});
        run(&mut s, "solid.box", arm);
        if let Some(x) = foot {
            let foot = json!({"length": 0.09, "width": 0.09, "height": 1.3, "corner": [x, 5, 9.91], "operation": "join", "targets": ["Slab"]});
            run(&mut s, "solid.box", foot);
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        let o = occurrence(&s, "Slabs");
        let r = run(&mut s, SWEEP, json!({"occurrence": o, "direction": [0, 1, 0], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1}));
        let p = pair(&r, "Slab", "Block");
        assert_eq!((f(&p["min_clearance"]), stretches(p)), (0.0, close), "foot at {foot:?}: {r}");
        assert_eq!((&p["certain"], &r["certain"]), (&json!(certain), &json!(certain)), "foot at {foot:?}: {r}");
        assert_eq!(p["uncertain"].as_str().unwrap_or_default().contains("only touch"), !certain, "foot at {foot:?}: {p}");
    }
}

/// `BB` pressed 0.00003 mm into `BA`, the two turned by 30 degrees about z and slid along the face
/// they meet in: no box is thin that way, but the layer is as thin as before, and a touch.
#[test]
fn a_touch_that_leans_is_a_touch() {
    let mut s = crate::session();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 10.0 - 0.00003);
    run(&mut s, "component.activate", json!({"component": 0}));
    let [a, b] = ["A", "B"].map(|name| occurrence(&s, name));
    for o in [a, b] {
        run(&mut s, "occurrence.move", json!({"occurrence": o, "axis": [0, 0, 1], "angle": "30 deg", "origin": [0, 0, 0], "move_grounded": true}));
    }
    let along = [-0.5, 0.75_f64.sqrt(), 0.0];
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": along, "from": 0, "to": 0.4, "step": 0.4, "gap_tolerance": 0.1}));
    let p = pair(&r, "BB", "BA");
    assert_eq!((f(&p["min_clearance"]), stretches(p).len(), &p["certain"]), (0.0, 0, &json!(true)), "{r}");
}

/// The cube of 0.1 mm stands 0.3 mm before `Block` (x from 0) and goes into it. What they share is
/// never the 0.01 mm³ that `inspect.clearance` calls an overlap, but the first contact is refined
/// by what tells the stretch too close: it is at 0.3.
#[test]
fn the_first_contact_of_a_small_part_is_where_it_goes_in() {
    let mut s = crate::session();
    block(&mut s, "Blocks", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Grains"}));
    run(&mut s, "solid.box", json!({"length": 0.1, "width": 0.1, "height": 0.1, "corner": [-0.4, 5, 5], "body_name": "Grain"}));
    let mut call = json!({"occurrence": occurrence(&s, "Grains"), "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1});
    for tolerance in [None, Some(0.01), Some(0.001)] {
        call["contact_tolerance"] = json!(tolerance);
        let r = run(&mut s, SWEEP, call.clone());
        let p = pair(&r, "Grain", "Block");
        assert!((f(&p["first_contact"]) - 0.3).abs() <= tolerance.unwrap_or(0.1), "{tolerance:?}: {r}");
        assert!(stretches(p).len() == 1 && encloses(stretches(p)[0], [0.3, 1.0], 0.1), "{tolerance:?}: {r}");
        assert_eq!((&p["certain"], &r["certain"]), (&json!(true), &json!(true)), "{tolerance:?}: {r}");
    }
}

/// `BB` is pressed 0.00006 mm into `BA` and slides along it for 1 mm. The faces of each are known
/// to 0.00002 mm and placed to 0.000001, together 0.000042: a layer as thin as that is a touch, one
/// from about twice that on an overlap. This one, 0.006 mm³ with a surface of 200 mm², may be either.
#[test]
fn a_layer_about_as_thin_as_the_faces_are_known_is_not_certain() {
    let mut s = crate::session();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 10.0 - 0.00006);
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "direction": [0, 1, 0], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1}));
    let p = pair(&r, "BB", "BA");
    assert_eq!((f(&p["min_clearance"]), &p["certain"], &r["certain"]), (0.0, &json!(false), &json!(false)), "{r}");
    assert!(p["uncertain"].as_str().unwrap_or_default().contains("only touch"), "{p}");
}

/// A joint that slides is followed as a slide is: `BB` on its rail is as far from `BA` as the
/// joint's value, touches it at 0 and overlaps it from there to -10.
#[test]
fn a_gap_tolerance_follows_a_joint_that_slides() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 20, "clearance": 2, "gap_tolerance": 0.01}));
    let p = pair(&r, "BB", "BA");
    let close = stretches(p);
    assert!(close.len() == 1 && encloses(close[0], [2.0, -10.0], 0.01), "{p}");
    assert_eq!((f(&p["min_clearance"]), &r["certain"]), (0.0, &json!(true)), "{r}");
}

/// A motion link can move a part another way between two positions than from the one to the other,
/// so a sweep with one is never certain, though every position can be measured.
#[test]
fn a_linked_joint_leaves_the_sweep_uncertain() {
    let mut s = slider();
    block(&mut s, "C", "BC", -40.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [0, 5, 5]}, "b": {"face": [-30, 5, 5]}, "name": "Other"}));
    run(&mut s, "joint.motion_link", json!({"a": "Rail", "b": "Other", "ratio": 1}));
    let b = occurrence(&s, "B");
    let r = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Rail", "from": 5, "to": 15, "step": 5, "against": ["BA"], "gap_tolerance": 0.01}));
    let p = pair(&r, "BB", "BA");
    assert!((f(&p["min_clearance"]) - 5.0).abs() < 1e-6, "{p}");
    assert_eq!((&r["certain"], &p["certain"], f(&p["min_clearance_at_least"])), (&json!(false), &json!(false), 0.0), "{r}");
    assert!(p["uncertain"].as_str().unwrap_or_default().contains("motion link"), "{p}");
}

/// A mesh body is measured on its triangles, and the reply says so: a cube's STL is the cube, so
/// `Block` slid along x under the one at y 13 to 19 passes it 3 mm away. Without `gap_tolerance`
/// it is left out, as before.
#[test]
fn a_mesh_body_is_measured_on_its_triangles() {
    let dir = std::env::temp_dir().join(format!("solidcraft-sweep-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cube.stl");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": [40, 13, 2], "body_name": "Cube"}));
    run(&mut part, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = crate::session();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Scan"}));
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
    assert_eq!(past_the_post(&mut s, 30.0, json!({"clearance": 20}))["pairs"], json!([]));
    // Within 4 mm while the cubes are within √(4² - 3²) = 2.646 of each other along x: from
    // 40 - 2.646 - 10 to 46 + 2.646. So it is with the mesh body slid the other way.
    let half = 7.0_f64.sqrt();
    for (moved, direction) in [("Carriage", 1), ("Scan", -1)] {
        let o = occurrence(&s, moved);
        let p = json!({"occurrence": o, "direction": [direction, 0, 0], "from": 0, "to": 100, "step": 25, "clearance": 4, "gap_tolerance": 0.01});
        let r = run(&mut s, SWEEP, p);
        let p = pair(&r, if moved == "Scan" { &mesh } else { "Block" }, if moved == "Scan" { "Block" } else { &mesh });
        assert!((f(&p["min_clearance"]) - 3.0).abs() <= 0.005 && (2.99 - 1e-5..=3.0).contains(&f(&p["min_clearance_at_least"])), "{p}");
        assert_eq!((&p["exact"], &p["certain"]), (&json!(false), &json!(true)), "{p}");
        let close = stretches(p);
        assert!(close.len() == 1 && (close[0][0] - (30.0 - half)).abs() <= 0.03 && (close[0][1] - (46.0 + half)).abs() <= 0.03, "{p}");
    }
}

/// The STL text of the boxes from `min` to `max`, one after the other.
fn boxes_stl(boxes: &[[[i32; 3]; 2]]) -> String {
    #[rustfmt::skip]
    const TRIANGLES: [[usize; 3]; 12] = [
        [0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4],
        [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5],
    ];
    let mut stl = String::from("solid boxes\n");
    for ends in boxes {
        // Corner `i` takes its x, y and z from the box's `max` where bit 0, 1 and 2 of it is set.
        let corner = |i: usize| (0..3).map(|k| ends[(i >> k) & 1][k].to_string()).collect::<Vec<_>>().join(" ");
        for t in TRIANGLES {
            let corners: String = t.iter().map(|&i| format!("vertex {}\n", corner(i))).collect();
            stl += &format!("facet normal 0 0 0\nouter loop\n{corners}endloop\nendfacet\n");
        }
    }
    stl + "endsolid boxes\n"
}

/// Adds a mesh body of `boxes` in the component `Scan` to `s`, and gives its name.
fn scan(s: &mut Session, test: &str, boxes: &[[[i32; 3]; 2]]) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-sweep-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("boxes.stl");
    std::fs::write(&path, boxes_stl(boxes)).unwrap();
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": "Scan"}));
    run(s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    run(s, "component.activate", json!({"component": 0}));
    let _ = std::fs::remove_dir_all(&dir);
    let meshes: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
    assert_eq!(meshes.len(), 1, "one mesh body holds all the boxes: {meshes:?}");
    meshes[0].clone()
}

/// The cube `Block` on the origin in the component `Carriage`, and a mesh body of `boxes` in the
/// component `Scan`; the mesh body's name too.
fn carriage_and_scan(test: &str, boxes: &[[[i32; 3]; 2]]) -> (Session, String) {
    let mut s = crate::session();
    block(&mut s, "Carriage", "Block", 0.0);
    let mesh = scan(&mut s, test, boxes);
    (s, mesh)
}

/// One mesh body of two cubes far apart: `Block`, x 36 to 46 at the first position and 42 to 52 at
/// the last, holds the second one (x 43 to 45, y and z 4 to 6) all the way without touching its
/// triangles, at least 1 mm away. The first one, beside it, tells nothing of the second.
#[test]
fn a_mesh_with_one_part_inside_a_body_overlaps_it() {
    let (mut s, mesh) = carriage_and_scan("parts", &[[[30, 30, 2], [32, 32, 4]], [[43, 4, 4], [45, 6, 6]]]);
    for (moved, direction) in [("Carriage", 1), ("Scan", -1)] {
        let o = occurrence(&s, moved);
        let r = run(&mut s, SWEEP, json!({"occurrence": o, "direction": [direction, 0, 0], "from": 36, "to": 42, "step": 3, "gap_tolerance": 0.1}));
        let p = pair(&r, if moved == "Scan" { &mesh } else { "Block" }, if moved == "Scan" { "Block" } else { &mesh });
        assert_eq!((f(&p["min_clearance"]), f(&p["min_clearance_at_least"]), stretches(p)), (0.0, 0.0, vec![[36.0, 42.0]]), "{p}");
        assert_eq!((&p["exact"], &p["certain"]), (&json!(false), &json!(true)), "{p}");
    }
}

/// A mesh bar (x 43 to 45, y 4 to 6, z -5 to 15) goes right through `Block` at every position:
/// the overlap is one of triangles, and the reply says so. `Block`'s own stand off its faces by a
/// twentieth of its display tolerance at least (its diagonal of 17.3 mm / 1000 / 20 = 0.00087),
/// which is more than half of a `gap_tolerance` of 0.0005: the pair is then not certain. With 0.1
/// they stand off by that display tolerance, 0.0173, and the true gap is no more than that.
#[test]
fn an_overlap_of_triangles_is_not_exact() {
    let (mut s, mesh) = carriage_and_scan("bar", &[[[43, 4, -5], [45, 6, 15]]]);
    let o = occurrence(&s, "Carriage");
    let mut call = json!({"occurrence": o, "direction": [1, 0, 0], "from": 36, "to": 42, "step": 3, "gap_tolerance": 0.1});
    let r = run(&mut s, SWEEP, call.clone());
    let p = pair(&r, "Block", &mesh);
    assert_eq!((f(&p["min_clearance"]), stretches(p)), (0.0, vec![[36.0, 42.0]]), "{p}");
    assert_eq!((&p["exact"], &p["certain"]), (&json!(false), &json!(true)), "{p}");
    assert!((f(&p["min_clearance_at_most"]) - 300.0_f64.sqrt() / 1000.0).abs() <= 2e-6, "{p}");
    (call["to"], call["step"], call["gap_tolerance"]) = (json!(36.004), json!(0.004), json!(0.0005));
    let r = run(&mut s, SWEEP, call);
    let p = pair(&r, "Block", &mesh);
    assert_eq!((&p["exact"], &p["certain"], &r["certain"]), (&json!(false), &json!(false), &json!(false)), "{r}");
    assert!(p["uncertain"].as_str().unwrap_or_default().contains("triangles"), "{p}");
}

/// A square mesh bar in a round bore: its edges, at (±3, ±4), are √(3² + 4²) = 5 mm from the axis
/// of the bore of radius 6, so 1 mm from its wall all along a slide along z. The triangles of the
/// wall have their corners on the circle and their sides nearer the axis, so they measure less.
/// The name of the bar and the occurrence of the bore are given too.
fn bar_in_a_bore(test: &str) -> (Session, String, u64) {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Sleeves"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 4, "corner": [-10, -10, 0], "body_name": "Sleeve"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 6, "height": 6, "operation": "cut", "targets": ["Sleeve"]}));
    let bar = scan(&mut s, test, &[[[-3, -4, -5], [3, 4, 15]]]);
    let o = occurrence(&s, "Sleeves");
    (s, bar, o)
}

/// The range the reply gives for the bar in the bore holds the 1 mm that the triangles do not
/// measure: from less than a tolerance below what they do to at most half a tolerance above it.
#[test]
fn the_range_of_a_gap_measured_on_triangles_holds_the_true_one() {
    let (mut s, bar, o) = bar_in_a_bore("bore");
    let r = run(&mut s, SWEEP, json!({"occurrence": o, "direction": [0, 0, 1], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1}));
    let p = pair(&r, "Sleeve", &bar);
    let [least, floor, most] = ["min_clearance", "min_clearance_at_least", "min_clearance_at_most"].map(|k| f(&p[k]));
    assert!(least < 1.0 - 1e-5, "the triangles measure less than there is: {p}");
    assert!(floor <= 1.0 && 1.0 <= most, "{p}");
    assert!(least - floor <= 0.1 + 1e-5 && most - least <= 0.05 + 1e-5, "{p}");
    assert_eq!((&p["exact"], &p["certain"], stretches(p).len()), (&json!(false), &json!(true), 0), "{p}");
}

/// A rail stands 0.9995 mm beside the sleeve (x up to 10), nearer than the bar is to the wall of
/// the bore: 1 mm, though its triangles measure less than the rail's gap. The boxes of the sleeve
/// and the bar meet, so that pair is the first measured; what it measured must not leave the
/// nearer rail out.
#[test]
fn a_nearer_pair_is_not_left_out_for_a_gap_measured_on_triangles() {
    let (mut s, bar, o) = bar_in_a_bore("bore-beside-a-rail");
    run(&mut s, "component.create", json!({"name": "Rails"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 20, "height": 10, "corner": [10.9995, -10, -2], "body_name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, SWEEP, json!({"occurrence": o, "direction": [0, 0, 1], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1}));
    let measured = f(&pair(&r, "Sleeve", &bar)["min_clearance"]);
    assert!(measured < 0.9995 - 1e-4, "the triangles measure less than the rail's gap: {r}");
    let p = pair(&r, "Sleeve", "Rail");
    assert!((f(&p["min_clearance"]) - 0.9995).abs() < 1e-6, "{p}");
    assert_eq!((&p["certain"], p.get("exact")), (&json!(true), None), "{p}");
}

/// The bar is 1 mm from the wall of the bore all the way, the triangles measure up to 0.029 mm (the
/// sleeve's display tolerance: its diagonal of 28.6 mm / 1000) less. Asked for 1 mm, they do not
/// tell that it is not too close, and the reply says so; for 0.5 or 1.5 mm they do.
#[test]
fn a_gap_on_triangles_right_at_the_clearance_is_not_certain() {
    let (mut s, bar, o) = bar_in_a_bore("bore-at-the-clearance");
    for (clearance, certain, close) in [(0.5, true, Some(vec![])), (1.0, false, None), (1.5, true, Some(vec![[0.0, 1.0]]))] {
        let call = json!({"occurrence": o, "direction": [0, 0, 1], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0.1, "clearance": clearance});
        let r = run(&mut s, SWEEP, call);
        let p = pair(&r, "Sleeve", &bar);
        assert_eq!((&p["certain"], &r["certain"]), (&json!(certain), &json!(certain)), "clearance {clearance}: {r}");
        assert!(close.is_none_or(|close| stretches(p) == close), "clearance {clearance}: {p}");
        let why = p["uncertain"].as_str().unwrap_or_default();
        assert_eq!(why.contains("triangles, which leave open"), !certain, "clearance {clearance}: {p}");
    }
}

/// A mesh plate that lies on top of `Block` (z 0 to 10) touches it all the way: its triangles, at a
/// distance of 0, are those of a slight overlap too. Without a clearance the two are told apart by
/// nothing, so the pair is not certain; it is closer than 0.5 mm in any case. Pressed 1 mm into
/// `Block` the plate overlaps it for certain.
#[test]
fn a_touch_on_triangles_is_not_certain_without_a_clearance() {
    for (bottom, clearance, certain) in [(10, 0.0, false), (10, 0.5, true), (9, 0.0, true)] {
        let (mut s, mesh) = carriage_and_scan(&format!("plate-{bottom}-{certain}"), &[[[30, 2, bottom], [60, 8, 12]]]);
        let o = occurrence(&s, "Carriage");
        let call = json!({"occurrence": o, "direction": [1, 0, 0], "from": 36, "to": 42, "step": 3, "gap_tolerance": 0.1, "clearance": clearance});
        let r = run(&mut s, SWEEP, call);
        let p = pair(&r, "Block", &mesh);
        assert_eq!((f(&p["min_clearance"]), stretches(p)), (0.0, vec![[36.0, 42.0]]), "bottom {bottom}, clearance {clearance}: {p}");
        assert_eq!((&p["certain"], &r["certain"]), (&json!(certain), &json!(certain)), "bottom {bottom}, clearance {clearance}: {r}");
    }
}

/// A sheet (y = 5, x 2 to 8, z 0 to 20) goes through `Block`: it is open, so whether the two
/// overlap cannot be told. A sweep of one position then has no gap at all, and the pair is not
/// certain, as over several positions.
#[test]
fn a_pair_that_could_not_be_measured_is_never_certain() {
    let mut s = crate::session();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[2, 5], [8, 5]]}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Sheet"}));
    let o = occurrence(&s, "Carriage");
    for to in [0, 1] {
        let r = run(&mut s, SWEEP, json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": to, "step": 1, "gap_tolerance": 0.1}));
        let p = pair(&r, "Block", "Sheet");
        assert_eq!((&p["min_clearance"], &p["certain"], &r["certain"]), (&Value::Null, &json!(false), &json!(false)), "to {to}: {r}");
        assert!(p["uncertain"].as_str().unwrap_or_default().contains("could not be measured"), "to {to}: {p}");
        assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(1), "to {to}: {r}");
    }
}

/// A 0.5 mm slat (x 1 to 1.5) slid through a beam (x 0 to 131) is free only in the beam's slot,
/// x 33.5 to 35: from 33.5 - 1 = 32.5 to 35 - 1.5 = 33.5. From 0 to 128 it is too close at both
/// ends, so the stretch is halved, and with it all its pieces: after 1, 2, 4, 8 and 16 halvings,
/// 31 in all, one more round is begun, whose 32 leave the pieces 128 / 64 = 2 mm long. Every
/// position measured is thus a multiple of 2, and none lies in the slot: not certain. From 32 to
/// 34 the first halving, at 33, finds it.
#[test]
fn a_long_stretch_that_may_come_free_is_not_certain() {
    let mut s = crate::session();
    for (component, body, corner, size) in [("Slats", "Slat", [1, 2, 2], [0.5, 8.0, 8.0]), ("Beams", "Beam", [0, 0, 0], [131.0, 12.0, 12.0])] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": component}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": body}));
    }
    run(&mut s, "solid.box", json!({"length": 1.5, "width": 10, "height": 12, "corner": [33.5, 1, 1], "operation": "cut", "targets": ["Beam"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let o = occurrence(&s, "Slats");
    let mut call = json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": 128, "step": 128, "gap_tolerance": 0.01});
    let r = run(&mut s, SWEEP, call.clone());
    let p = pair(&r, "Slat", "Beam");
    assert_eq!((f(&p["min_clearance"]), stretches(p)), (0.0, vec![[0.0, 128.0]]), "{p}");
    assert_eq!((&p["certain"], &r["certain"]), (&json!(false), &json!(false)), "{r}");
    assert!(p["uncertain"].as_str().unwrap_or_default().contains("may come free"), "{p}");

    (call["from"], call["to"], call["step"]) = (json!(32), json!(34), json!(2));
    let r = run(&mut s, SWEEP, call);
    let close = stretches(pair(&r, "Slat", "Beam"));
    assert!(close.len() == 2 && encloses(close[0], [32.0, 32.5], 0.01) && encloses(close[1], [33.5, 34.0], 0.01), "{r}");
    assert_eq!(r["certain"], true, "{r}");
}

/// Only a slide is followed between its positions so far. A joint that turns is measured at the
/// positions tried alone, as without `gap_tolerance`; the reply says so and is not certain.
#[test]
fn a_gap_tolerance_on_a_joint_that_turns_says_that_only_the_positions_were_measured() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    let mut p = json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 180, "step": 45, "clearance": 5});
    let plain = run(&mut s, SWEEP, p.clone());
    p["gap_tolerance"] = json!(0.01);
    let r = run(&mut s, SWEEP, p);
    assert_eq!(r["certain"], false, "{r}");
    let note = r["sampling"].as_str().unwrap_or_default();
    assert!(note.starts_with(plain["sampling"].as_str().unwrap()) && note.contains("this joint turns"), "{r}");
    assert_eq!((&r["pairs"], &r["steps"], r.get("unchecked")), (&plain["pairs"], &plain["steps"], None), "{r}");
}
