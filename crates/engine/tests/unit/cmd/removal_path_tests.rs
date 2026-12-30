use serde_json::{Value, json};

use crate::Session;
use crate::schema::ParamCheck;

const PATH: &str = "inspect.removal_path";
const FIND: &str = "inspect.find_removal_path";
/// `gap_tolerance` when it is left out (mm).
const TOLERANCE: f64 = 0.01;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, p: &Value) -> String {
    match s.execute(PATH, p) {
        Ok(v) => panic!("{p} should be refused: {v}"),
        Err(e) => e.to_string(),
    }
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// A box of `size` with its least corner at `corner`, in the component that is active.
fn solid(s: &mut Session, body: &str, size: [f64; 3], corner: [f64; 3]) {
    let [length, width, height] = size;
    run(s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": body}));
}

/// A component with one box.
fn part(s: &mut Session, component: &str, body: &str, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    solid(s, body, size, corner);
    run(s, "component.activate", json!({"component": 0}));
}

/// A gate of two boxes 24 × 60 × 4 (`Left`, `Right`) with a gap of `gap` along X between them, its
/// middle on the Z axis, and above it the rod `Bar`, 30 × 8 × 2, lying along X with its bottom face at
/// z = 8. The gate is the first part, so it is grounded.
fn gate(gap: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Gate"}));
    solid(&mut s, "Left", [24.0, 60.0, 4.0], [-gap / 2.0 - 24.0, -30.0, 0.0]);
    solid(&mut s, "Right", [24.0, 60.0, 4.0], [gap / 2.0, -30.0, 0.0]);
    part(&mut s, "Rod", "Bar", [30.0, 8.0, 2.0], [-15.0, -4.0, 8.0]);
    s
}

/// Joins two occurrences where they stand.
fn joined(s: &mut Session, kind: &str, name: &str, [a, b]: [u64; 2], at: Value) {
    let before = placements(s);
    run(s, "joint.as_built", json!({"type": kind, "a": a, "b": b, "at": at, "name": name}));
    assert_eq!(before, placements(s), "{name} moves nothing");
}

/// Turned a quarter about the Z axis, down through the gate, and turned back.
fn turned_route() -> Value {
    json!([{"turn": 90, "axis": [0, 0, 1]}, {"move": [0, 0, -16]}, {"turn": -90, "axis": [0, 0, 1]}])
}

fn placements(s: &Session) -> Vec<solidcraft_doc::Mat> {
    s.doc.occurrences.iter().map(|o| o.transform).collect()
}

fn results(r: &Value) -> Vec<&str> {
    r["legs"].as_array().unwrap().iter().map(|leg| leg["result"].as_str().unwrap()).collect()
}

fn near(got: &Value, want: f64, by: f64) -> bool {
    (f(got) - want).abs() <= by
}

/// The rod is 30 mm long over a gap of 12 mm: straight down, its bottom face (z = 8) meets the gate's
/// top (z = 4) after 4 mm.
#[test]
fn a_rod_across_a_gate_is_stopped_where_it_meets_it() {
    let mut s = gate(12.0);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [0, 0, -16]}]}));
    assert_eq!((&r["result"], results(&r)), (&json!("blocked"), vec!["blocked"]), "{r}");
    let block = &r["blocked_by"];
    assert_eq!((&block["leg"], &block["unit"], &block["a"], &block["exact"]), (&json!(1), &json!("mm"), &json!("Bar"), &json!(true)), "{r}");
    assert!(block["b"] == "Left" || block["b"] == "Right", "{r}");
    assert!(near(&block["at"], 4.0, TOLERANCE) && near(&block["clear_to"], 4.0, TOLERANCE) && near(&block["travelled"], 4.0, TOLERANCE), "{r}");
    assert!(f(&block["clear_to"]) < f(&block["at"]), "{r}");
    assert_eq!((&r["unsettled"], &r["min_clearance"]), (&json!([]), &Value::Null), "{r}");
}

/// Turned a quarter, the rod is 8 mm wide in the gap of 12 mm: 2 mm of room on each side, and no less
/// anywhere, for over the gate and under it the rod stays 4 mm clear of it (8 - 4, and 0 - (10 - 16)
/// = 6). So it goes, there and back.
#[test]
fn a_rod_turned_first_goes_through_the_gate_both_ways() {
    let mut s = gate(12.0);
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    for reverse in [false, true] {
        let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route(), "reverse": reverse}));
        assert_eq!((&r["result"], results(&r)), (&json!("free"), vec!["free"; 3]), "{r}");
        assert_eq!((&r["blocked_by"], &r["unsettled"], &r["reversed"]), (&Value::Null, &json!([]), &json!(reverse)), "{r}");
        let least = &r["min_clearance"];
        assert!(near(&least["distance"], 2.0, TOLERANCE) && f(&least["at_least"]) >= 2.0 - TOLERANCE, "{r}");
        assert_eq!((&least["leg"], &least["a"], &least["exact"]), (&json!(2), &json!("Bar"), &json!(true)), "{r}");
        // It is measured straight across, from the rod's side to the gate's.
        assert!(near(&least["from"][0], 4.0 * f(&least["from"][0]).signum(), 1e-6), "{r}");
        assert!(near(&least["to"][0], 6.0 * f(&least["from"][0]).signum(), 1e-6), "{r}");
    }
    assert_eq!((before, undo), (s.doc.to_json(), s.undo.len()), "nothing of the design changed");
}

/// In a gap of 7 mm the rod, 8 mm wide, does not go in turned either: it is stopped on the second leg,
/// again after 4 mm. Played backwards it is under the gate (its top at 10 - 16 = -6, the gate's
/// bottom at 0): turned back there it is free, and going up it is stopped after 6 mm, at 10 of 16.
#[test]
fn a_gate_too_narrow_for_the_rod_stops_it_after_the_turn_too() {
    let mut s = gate(7.0);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    assert_eq!((&r["result"], results(&r)), (&json!("blocked"), vec!["free", "blocked", "not_played"]), "{r}");
    let block = &r["blocked_by"];
    assert!(block["leg"] == 2 && near(&block["at"], 4.0, TOLERANCE) && near(&block["travelled"], 4.0, TOLERANCE), "{r}");
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route(), "reverse": true}));
    assert_eq!((&r["result"], results(&r)), (&json!("blocked"), vec!["not_played", "blocked", "free"]), "{r}");
    let block = &r["blocked_by"];
    assert!(block["leg"] == 2 && near(&block["at"], 10.0, TOLERANCE) && near(&block["travelled"], 6.0, TOLERANCE), "{r}");
    assert!(f(&block["at"]) < f(&block["clear_to"]), "{r}");
}

/// The angle in degrees at which the rod, turning about the Z axis, meets a post at x and y from 9 to 11:
/// its side, 4 mm from the axis, reaches the post's corner (11, 9), √202 mm from it, once the corner is
/// asin(4 / √202) from the rod's middle line, that is at atan(9 / 11) - asin(4 / √202) = 22.94.
fn post_met_at() -> f64 {
    (cad_geom::det::atan(9.0 / 11.0) - cad_geom::det::asin(4.0 / 202.0_f64.sqrt())).to_degrees()
}

/// A post at x and y from 9 to 11 stands clear of the rod at both ends of a quarter turn: 5 mm from
/// its long side (y from -4 to 4 before, x from -4 to 4 after). On the way the rod runs into it
/// ([`post_met_at`]). The way back it is the corner (9, 11), by the same angle.
#[test]
fn a_post_met_only_during_the_turn_stops_the_rod() {
    let mut s = gate(12.0);
    part(&mut s, "Post", "Pin", [2.0, 2.0, 4.0], [9.0, 9.0, 7.0]);
    let hit = post_met_at();
    // What is known to 0.01 mm at the rod's far corner, √(15² + 4²) mm from the axis, in degrees.
    let by = (TOLERANCE / 241.0_f64.sqrt()).to_degrees() * 2.0;
    for (reverse, at) in [(false, hit), (true, 90.0 - hit)] {
        let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"turn": 90, "axis": [0, 0, 1]}], "reverse": reverse}));
        assert_eq!(r["result"], "blocked", "{r}");
        let block = &r["blocked_by"];
        assert_eq!((&block["a"], &block["b"], &block["unit"]), (&json!("Bar"), &json!("Pin"), &json!("degrees")), "{r}");
        assert!(near(&block["at"], at, by) && near(&block["travelled"], hit, by), "{at}: {r}");
    }
    // The other way round, at the same corners' mirror images there is no post: the rod is free.
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"turn": -20, "axis": [0, 0, 1]}]}));
    assert_eq!(r["result"], "free", "{r}");
    // Its far end comes round to the post after a half turn: by -157.06 degrees.
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"turn": -180, "axis": [0, 0, 1]}]}));
    let block = &r["blocked_by"];
    assert!(near(&block["at"], -(90.0 + hit), by) && near(&block["travelled"], 90.0 + hit, by), "{r}");
}

/// A part may slide along another that it rests on, and turn on it: a touch is no overlap. Pushed into
/// it, it is stopped at once.
#[test]
fn a_part_may_slide_along_what_it_rests_on() {
    let mut s = gate(12.0);
    part(&mut s, "Table", "Top", [200.0, 200.0, 2.0], [-100.0, -100.0, 6.0]);
    let route = json!([{"move": [5, 0, 0]}, {"turn": 10, "axis": [0, 0, 1]}]);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": route, "gap_tolerance": 0.1}));
    assert_eq!((&r["result"], f(&r["min_clearance"]["distance"]), &r["min_clearance"]["b"]), (&json!("free"), 0.0, &json!("Top")), "{r}");
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [5, 0, -0.5]}], "gap_tolerance": 0.1}));
    assert!(r["result"] == "blocked" && near(&r["blocked_by"]["travelled"], 0.0, 0.1), "{r}");
}

/// A turn that ends where it starts is followed all the same.
#[test]
fn a_full_turn_is_not_no_turn() {
    let mut s = gate(12.0);
    let route = json!([{"turn": 360, "axis": [0, 0, 1]}]);
    assert_eq!(run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": route}))["result"], "free");
    part(&mut s, "Post", "Pin", [2.0, 2.0, 4.0], [9.0, 9.0, 7.0]);
    assert_eq!(run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": route}))["result"], "blocked");
}

/// With a `clearance` the rod needs that much room: 1.9 mm it has, 2.1 mm it does not.
#[test]
fn a_clearance_is_the_room_the_part_needs() {
    let mut s = gate(12.0);
    let mut call = json!({"occurrences": ["Rod"], "route": turned_route(), "clearance": 1.9});
    assert_eq!(run(&mut s, PATH, call.clone())["result"], "free");
    call["clearance"] = json!(2.1);
    let r = run(&mut s, PATH, call);
    // Down until its bottom face is within √(2.1² - 2²) mm of the gate's top, beside it.
    let at = 4.0 - (2.1_f64 * 2.1 - 4.0).sqrt();
    assert!(r["result"] == "blocked" && r["blocked_by"]["leg"] == 2 && near(&r["blocked_by"]["at"], at, 0.05), "{at}: {r}");
}

/// A turn is about the line through `pivot`, which with a `frame` is a place in it, and its angle has
/// a sign. The rod lies along X from -15 to 15; about its end at x = -15 it goes round to that end's
/// side.
#[test]
fn a_turn_is_about_its_pivot_in_its_frame() {
    let mut s = gate(12.0);
    let moved = |s: &mut Session, route: Value| {
        let r = run(s, PATH, json!({"occurrences": ["Rod"], "route": route}));
        let m: Vec<f64> = r["legs"].as_array().unwrap().last().unwrap()["moved"]["matrix"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| row.as_array().unwrap())
            .map(f)
            .collect();
        move |p: [f64; 3]| [0, 1, 2].map(|i| m[4 * i] * p[0] + m[4 * i + 1] * p[1] + m[4 * i + 2] * p[2] + m[4 * i + 3])
    };
    let is = |got: [f64; 3], want: [f64; 3]| assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9), "{got:?} is not {want:?}");
    // The far end (15, 0, 8), 30 mm from the pivot, goes to +Y by 90 degrees and to -Y by -90.
    is(moved(&mut s, json!([{"turn": 90, "axis": [0, 0, 1], "pivot": [-15, 0, 0]}]))([15.0, 0.0, 8.0]), [-15.0, 30.0, 8.0]);
    is(moved(&mut s, json!([{"turn": -90, "axis": [0, 0, 5], "pivot": [-15, 0, 0]}]))([15.0, 0.0, 8.0]), [-15.0, -30.0, 8.0]);
    // The rod's frame goes with it: 10 mm up, and then along its own X, which a quarter turn has
    // taken to the world's Y.
    let frame = occurrence(&s, "Rod");
    let route = json!([{"turn": 90, "axis": [0, 0, 1]}, {"move": [10, 0, 0], "frame": frame}, {"turn": -90, "axis": [0, 0, 1], "frame": "Rod"}]);
    is(moved(&mut s, route)([15.0, 0.0, 8.0]), [15.0, 10.0, 8.0]);
    // That of a part that stands does not: its X is the world's.
    let route = json!([{"turn": 90, "axis": [0, 0, 1]}, {"move": [0, 0, 5], "frame": "Gate"}, {"move": [10, 0, 0], "frame": "Gate"}]);
    is(moved(&mut s, route)([15.0, 0.0, 8.0]), [10.0, 15.0, 13.0]);
}

/// A part that is grounded is not moved, and neither is the design's root; one held by a rigid joint
/// is stopped at the start, by name, unless the joint is taken apart or the other part goes along.
#[test]
fn fixed_parts_stay_and_joints_are_kept() {
    let mut s = gate(12.0);
    let route = json!([{"move": [0, 0, 10]}]);
    let e = refused(&mut s, &json!({"occurrences": ["Gate"], "route": route}));
    assert!(e.contains("Gate") && e.contains("grounded"), "{e}");
    assert!(refused(&mut s, &json!({"occurrences": [0], "route": route})).contains("root"));
    let e = refused(&mut s, &json!({"occurrences": ["Rod", "Gate"], "route": route}));
    assert!(e.contains("grounded"), "one of the two is grounded: {e}");

    part(&mut s, "Cap", "Lid", [4.0, 4.0, 4.0], [-2.0, -2.0, 10.0]);
    run(&mut s, "joint.rigid_group", json!({"occurrences": ["Rod", "Cap"]}));
    let group = s.doc.assembly.joints[0].clone();
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": route}));
    let block = &r["blocked_by"];
    assert_eq!((&r["result"], &block["joint"]["id"], &block["joint"]["name"]), (&json!("blocked"), &json!(group.id), &json!(group.name)), "{r}");
    assert_eq!((f(&block["travelled"]), block.get("a")), (0.0, None), "{r}");
    assert_eq!(r["kept_joints"], json!([{"id": group.id, "name": group.name}]), "{r}");
    // Both go, held together: nothing is above them.
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod", "Cap"], "route": route}));
    assert_eq!((&r["result"], r.get("kept_joints")), (&json!("free"), None), "{r}");
    // Apart, the rod touches the cap from the start, and goes into it.
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": route, "release": [group.name]}));
    assert_eq!((&r["result"], &r["blocked_by"]["b"], &r["released_joints"][0]["id"]), (&json!("blocked"), &json!("Lid"), &json!(group.id)), "{r}");
    assert!(near(&r["blocked_by"]["travelled"], 0.0, TOLERANCE), "{r}");
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [0, 0, -3]}], "release": [group.id]}));
    assert_eq!(r["result"], "free", "{r}");
}

/// The rod on a slider along X, whose value may go from -5 to 5: along it the rod goes 5 mm either way,
/// across it nowhere.
#[test]
fn a_kept_slider_lets_the_part_go_along_it_to_its_limit() {
    let mut s = gate(12.0);
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "slider", "Rail", [gate, rod], json!({"point": [0, 0, 6], "z": [1, 0, 0]}));
    let go = |s: &mut Session, by: Value| run(s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": by}]}));
    assert_eq!(go(&mut s, json!([20, 0, 0]))["result"], "free");
    let r = go(&mut s, json!([0, 20, 0]));
    assert_eq!((&r["result"], &r["blocked_by"]["joint"]["name"], f(&r["blocked_by"]["travelled"])), (&json!("blocked"), &json!("Rail"), 0.0), "{r}");
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -5, "max": 5}));
    for along in [20, -20] {
        let r = go(&mut s, json!([along, 0, 0]));
        let block = &r["blocked_by"];
        assert_eq!((&r["result"], &block["joint"]["name"]), (&json!("blocked"), &json!("Rail")), "{r}");
        assert!(near(&block["travelled"], 5.0, 1e-3), "{r}");
    }
    assert_eq!(go(&mut s, json!([4, 0, 0]))["result"], "free");
    // A turn about the rail's own line is no way along it.
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"turn": 30, "axis": [1, 0, 0], "pivot": [0, 0, 6]}]}));
    assert_eq!((&r["result"], &r["blocked_by"]["joint"]["name"]), (&json!("blocked"), &json!("Rail")), "{r}");
}

/// The rod on a hinge about the Z axis that may turn from 0 to 60 degrees: about it the rod goes that
/// far, about any other line nowhere, and not in a straight line either.
#[test]
fn a_kept_hinge_lets_the_part_turn_about_it_to_its_limit() {
    let mut s = gate(12.0);
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "revolute", "Hinge", [gate, rod], json!({"point": [0, 0, 6], "z": [0, 0, 1]}));
    let go = |s: &mut Session, point: Value| run(s, PATH, json!({"occurrences": ["Rod"], "route": [point]}));
    assert_eq!(go(&mut s, json!({"turn": 360, "axis": [0, 0, 1]}))["result"], "free", "without limits");
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 60}));
    let r = go(&mut s, json!({"turn": 90, "axis": [0, 0, 1]}));
    let back = go(&mut s, json!({"turn": -90, "axis": [0, 0, 1]}));
    let travelled = [&r, &back].map(|r| f(&r["blocked_by"]["travelled"]));
    // Which way the joint counts is its own matter: 60 degrees one way and none the other.
    assert!(
        (travelled[0] - 60.0).abs() < 1e-3 && travelled[1].abs() < 1e-3 || (travelled[1] - 60.0).abs() < 1e-3 && travelled[0].abs() < 1e-3,
        "{travelled:?}"
    );
    for point in [json!({"turn": 20, "axis": [0, 0, 1], "pivot": [5, 0, 0]}), json!({"turn": 20, "axis": [1, 0, 0]}), json!({"move": [0, 0, 1]})] {
        let r = go(&mut s, point.clone());
        assert_eq!((&r["result"], f(&r["blocked_by"]["travelled"])), (&json!("blocked"), 0.0), "{point}: {r}");
    }
}

/// What a joint has turned by on one leg counts on the next, though the part stands as it did a full turn
/// before: with a limit of 360 degrees a quarter turn after a full one is past it, and with one of 270
/// degrees it may go to 200 and on to 250, and from there to 270 only. Played back it is the same way.
#[test]
fn a_joint_turns_on_from_one_leg_to_the_next() {
    let mut s = gate(12.0);
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "revolute", "Hinge", [gate, rod], json!({"point": [0, 0, 6], "z": [0, 0, 1]}));
    let go = |s: &mut Session, turns: &[i32], reverse: bool| {
        let route: Vec<Value> = turns.iter().map(|turn| json!({"turn": turn, "axis": [0, 0, 1]})).collect();
        run(s, PATH, json!({"occurrences": ["Rod"], "route": route, "reverse": reverse}))
    };
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 360}));
    let r = go(&mut s, &[360, 90], false);
    assert_eq!((&r["result"], results(&r), &r["blocked_by"]["joint"]["name"]), (&json!("blocked"), vec!["free", "blocked"], &json!("Hinge")), "{r}");
    assert!(near(&r["blocked_by"]["travelled"], 0.0, 1e-3), "{r}");
    // At its far end the way back starts at 450 degrees.
    let r = go(&mut s, &[360, 90], true);
    assert_eq!((&r["result"], results(&r)), (&json!("blocked"), vec!["not_played", "blocked"]), "{r}");
    assert!(r["blocked_by"]["reason"].as_str().unwrap().contains("past its limit where the leg starts"), "{r}");
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 270}));
    for reverse in [false, true] {
        let r = go(&mut s, &[200, 50], reverse);
        assert_eq!((&r["result"], results(&r)), (&json!("free"), vec!["free"; 2]), "{r}");
    }
    let r = go(&mut s, &[200, 50, 60], false);
    assert_eq!((&r["result"], results(&r)), (&json!("blocked"), vec!["free", "free", "blocked"]), "{r}");
    assert!(near(&r["blocked_by"]["travelled"], 20.0, 1e-3), "{r}");
}

/// An arm, 2 to 22 mm from the hinge it turns on, beside a post 30 mm from it that it never meets.
fn arm(limits: [i32; 2]) -> Session {
    let mut s = crate::session();
    part(&mut s, "Post", "Pin", [2.0; 3], [30.0, -1.0, 0.0]);
    part(&mut s, "Arm", "Bar", [20.0, 2.0, 2.0], [2.0, -1.0, 0.0]);
    let (post, arm) = (occurrence(&s, "Post"), occurrence(&s, "Arm"));
    joined(&mut s, "revolute", "Hinge", [post, arm], json!({"point": [0, 0, 1], "z": [0, 0, 1]}));
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": limits[0], "max": limits[1]}));
    s
}

/// The arm is past the post in -Y once all of it is below y = -1. After 200 degrees its highest corner is
/// at 2 sin 200 + cos 20 = 0.26, after 300 degrees at 2 sin 300 + cos 60 = -1.23: three legs of 100
/// degrees take it out where the hinge goes on to 330, and none do where it ends at 250. With limits
/// 200 degrees either way the same place is come to by 200 degrees and by -160, and what may follow is not
/// the same: of the five legs of up to two, the ones to 400 and to -320 are stopped.
#[test]
fn a_search_counts_the_turns_of_a_joint() {
    let call = |legs: Value, out: Value, most: usize| json!({"occurrences": ["Arm"], "legs": legs, "out": out, "max_legs": most});
    let turn = |by: i32| json!({"turn": by, "axis": [0, 0, 1]});
    let mut s = arm([0, 330]);
    let r = run(&mut s, FIND, call(json!([turn(100)]), json!([0, -1, 0]), 4));
    assert_eq!((&r["result"], &r["route"]), (&json!("found"), &json!([turn(100), turn(100), turn(100)])), "{r}");
    let r = run(&mut s, PATH, json!({"occurrences": ["Arm"], "route": r["route"]}));
    assert_eq!(r["result"], "free", "{r}");
    let r = run(&mut arm([0, 250]), FIND, call(json!([turn(100)]), json!([0, -1, 0]), 4));
    assert_eq!((&r["result"], &r["legs_checked"], &r["legs_blocked"]), (&json!("undecided"), &json!(3), &json!(1)), "{r}");
    let r = run(&mut arm([-200, 200]), FIND, call(json!([turn(200), turn(-160)]), json!([0, 0, 1]), 2));
    assert_eq!((&r["result"], &r["legs_checked"], &r["legs_blocked"]), (&json!("undecided"), &json!(5), &json!(2)), "{r}");
}

/// A leg that a joint stops has no room to tell, as one that a body stops: the least room is that on the
/// legs the part gets through.
#[test]
fn a_leg_stopped_by_a_joint_tells_no_room() {
    let mut s = gate(12.0);
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "slider", "Rail", [gate, rod], json!({"point": [0, 0, 6], "z": [1, 0, 0]}));
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -5, "max": 5}));
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [20, 0, 0]}]}));
    assert_eq!((results(&r), &r["legs"][0]["min_clearance"], &r["min_clearance"]), (vec!["blocked"], &Value::Null, &Value::Null), "{r}");
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [4, 0, 0]}, {"move": [20, 0, 0]}]}));
    assert_eq!((results(&r), &r["min_clearance"]["leg"]), (vec!["free", "blocked"], &json!(1)), "{r}");
    assert!(near(&r["legs"][0]["min_clearance"], 4.0, TOLERANCE) && r["legs"][1]["min_clearance"].is_null(), "{r}");
}

/// A motion link would have another part move with this one: that is refused, not ignored.
#[test]
fn a_linked_joint_has_to_be_released() {
    let mut s = gate(12.0);
    part(&mut s, "Far", "FarBox", [5.0, 5.0, 5.0], [200.0, 0.0, 0.0]);
    let (gate, rod, far) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"), occurrence(&s, "Far"));
    joined(&mut s, "revolute", "One", [gate, rod], json!({"point": [0, 0, 0], "z": [0, 0, 1]}));
    joined(&mut s, "revolute", "Two", [gate, far], json!({"point": [200, 0, 0], "z": [0, 0, 1]}));
    run(&mut s, "joint.motion_link", json!({"a": "One", "b": "Two", "ratio": 2}));
    let mut call = json!({"occurrences": ["Rod"], "route": [{"turn": 20, "axis": [0, 0, 1]}]});
    let e = refused(&mut s, &call);
    assert!(e.contains("One") && e.contains("release"), "{e}");
    call["release"] = json!(["One"]);
    assert_eq!(run(&mut s, PATH, call)["result"], "free");
}

/// A route that cannot be settled is not free. Pressed for time the check says which stretch it did
/// not come to, and a leg it did come to keeps its result.
#[test]
fn what_is_not_settled_is_not_free() {
    let mut s = gate(12.0);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route(), "budget_s": 1e-9}));
    assert_eq!((&r["result"], results(&r)), (&json!("undecided"), vec!["undecided"; 3]), "{r}");
    let open = r["unsettled"].as_array().unwrap();
    assert_eq!(open.len(), 3, "{r}");
    assert_eq!((&open[0]["leg"], f(&open[0]["from"]), f(&open[0]["to"]), &open[0]["unit"]), (&json!(1), 0.0, 90.0, &json!("degrees")), "{r}");
    assert_eq!((&r["blocked_by"], &r["min_clearance"]), (&Value::Null, &Value::Null), "{r}");
    assert!(r["checked"].as_str().unwrap().contains("not shown to be free"), "{r}");
    // The joints are followed for as long as there is time too: what this one allows is not known.
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "slider", "Rail", [gate, rod], json!({"point": [0, 0, 6], "z": [1, 0, 0]}));
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": [{"move": [0, 20, 0]}], "budget_s": 1e-9}));
    assert_eq!((&r["result"], &r["blocked_by"]), (&json!("undecided"), &Value::Null), "{r}");
    let open = r["unsettled"].as_array().unwrap();
    let told = |u: &Value| u["joint"]["name"] == "Rail" && u["reason"].as_str().unwrap().contains("the time ran out");
    assert!(open.iter().any(told), "{r}");
}

/// What a drag shows for the moment is not the design: the part is measured, and told to be out, where the
/// design has it.
#[test]
fn what_a_drag_shows_changes_no_answer() {
    let mut s = gate(12.0);
    let calls = [(PATH, json!({"occurrences": ["Rod"], "route": turned_route()})), (FIND, sought())];
    let untimed = |mut r: Value| {
        r["elapsed_ms"] = Value::Null;
        r
    };
    let still = calls.clone().map(|(id, p)| untimed(run(&mut s, id, p)));
    let (rod, mut shown) = s.doc.occurrences.iter().find(|o| o.name == "Rod:1").map(|o| (o.id, o.transform)).unwrap();
    shown[3][2] -= 100.0;
    s.drag_preview = Some(solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(rod, shown)].into() });
    let dragged = calls.map(|(id, p)| untimed(run(&mut s, id, p)));
    assert_eq!(still, dragged);
    assert_eq!((&still[0]["result"], still[1]["route"].as_array().map(Vec::len)), (&json!("free"), Some(2)));
}

/// Stopped at any point, the check is refused whole and leaves the design as it was.
#[test]
fn a_cancelled_check_changes_nothing() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct After(AtomicUsize);
    impl solidcraft_kernel::watch::Watch for After {
        fn cancelled(&self) -> bool {
            self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let mut s = gate(12.0);
    let before = (s.doc.to_json(), s.undo.len(), placements(&s));
    for (id, p, whole) in [(PATH, json!({"occurrences": ["Rod"], "route": turned_route()}), "free"), (FIND, sought(), "found")] {
        for checks in [0, 1, 3, 10, 30] {
            let r = solidcraft_kernel::watch::watching(Arc::new(After(AtomicUsize::new(checks))), || s.execute(id, &p));
            assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{id} after {checks} checks: {r:?}");
            assert_eq!(before, (s.doc.to_json(), s.undo.len(), placements(&s)), "{id} after {checks} checks");
        }
        assert_eq!(run(&mut s, id, p)["result"], whole);
    }
}

/// The part is told by its occurrence's id, which stays when the design is saved and opened again,
/// and so does the `basis` of a reply. A change to what it rests on makes it outdated: a body in the
/// way, the part's place, a joint. One to anything else does not.
#[test]
fn a_reply_holds_after_a_reload_and_not_after_a_change() {
    let mut s = gate(12.0);
    let rod = occurrence(&s, "Rod");
    let call = json!({"occurrences": [rod], "route": turned_route()});
    let r = run(&mut s, PATH, call.clone());
    let basis = r["basis"].clone();
    assert!(basis.is_string(), "{r}");
    let asked = |s: &mut Session, basis: &Value| {
        let mut call = call.clone();
        call["basis"] = basis.clone();
        run(s, PATH, call)
    };
    let same = asked(&mut s, &basis);
    assert_eq!((&same["result"], &same["measurements"], &same["basis"]), (&json!("unchanged"), &json!(0), &basis), "{same}");
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut again = crate::session_new(crate::io::read_design(&bytes).unwrap());
    let r = asked(&mut again, &basis);
    assert_eq!((&r["result"], &r["occurrences"]), (&json!("unchanged"), &json!([{"id": rod, "name": "Rod:1"}])), "{r}");
    assert_eq!(run(&mut again, PATH, call.clone())["result"], "free");
    // A post where the rod goes round.
    part(&mut again, "Post", "Pin", [2.0, 2.0, 4.0], [9.0, 9.0, 7.0]);
    assert_eq!(asked(&mut again, &basis)["result"], "outdated");
    let r = run(&mut again, PATH, call.clone());
    assert_eq!(r["result"], "blocked", "{r}");
    // The post moved: outdated again. Moved back, the same as before.
    let post = occurrence(&again, "Post");
    let there = r["basis"].clone();
    run(&mut again, "occurrence.move", json!({"occurrence": post, "translate": [50, 0, 0]}));
    assert_eq!(asked(&mut again, &there)["result"], "outdated");
    // Another route is another question.
    let mut other = call.clone();
    (other["route"], other["basis"]) = (json!([{"move": [0, 0, 1]}]), basis.clone());
    assert_eq!(run(&mut s, PATH, other)["result"], "outdated");
    run(&mut s, "occurrence.move", json!({"occurrence": rod, "translate": [0, 0, 1]}));
    assert_eq!(asked(&mut s, &basis)["result"], "outdated", "the rod is somewhere else");
}

/// The STL text of the box from `min` to `max`, whose edges are 1 mm or more.
fn box_stl([min, max]: [[i32; 3]; 2]) -> String {
    #[rustfmt::skip]
    const TRIANGLES: [[usize; 3]; 12] = [
        [0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4],
        [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5],
    ];
    // Corner `i` takes its x, y and z from `max` where bit 0, 1 and 2 of it is set.
    let corner = |i: usize| (0..3).map(|k| if (i >> k) & 1 == 1 { max[k] } else { min[k] }.to_string()).collect::<Vec<_>>().join(" ");
    let facet = |t: &[usize; 3]| {
        let corners: String = t.iter().map(|&i| format!("vertex {}\n", corner(i))).collect();
        format!("facet normal 0 0 0\nouter loop\n{corners}endloop\nendfacet\n")
    };
    format!("solid box\n{}endsolid box\n", TRIANGLES.iter().map(facet).collect::<String>())
}

/// Adds a mesh body of the box `ends` in a component of its own, and gives its name.
fn scan(s: &mut Session, test: &str, ends: [[i32; 3]; 2]) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-removal-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("box.stl");
    std::fs::write(&path, box_stl(ends)).unwrap();
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": "Scan"}));
    run(s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    run(s, "component.activate", json!({"component": 0}));
    let _ = std::fs::remove_dir_all(&dir);
    s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap()
}

/// A mesh body at the other end of the assembly changes nothing: not the result, not what is open.
#[test]
fn a_mesh_far_from_the_way_changes_nothing() {
    let mut s = gate(12.0);
    let without = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    scan(&mut s, "far", [[500, 0, 0], [510, 10, 10]]);
    let with = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    for key in ["result", "blocked_by", "unsettled", "min_clearance", "unchecked"] {
        assert_eq!(without.get(key), with.get(key), "{key}: {with}");
    }
    assert_eq!((&with["result"], with.get("unchecked")), (&json!("free"), None), "{with}");
}

/// A mesh body in the way is measured on its triangles, and stops the rod as a solid does: here a box
/// where the post of `a_post_met_only_during_the_turn_stops_the_rod` stands. The reply says so.
#[test]
fn a_mesh_in_the_way_is_never_passed() {
    let mut s = gate(12.0);
    let mesh = scan(&mut s, "way", [[9, 9, 7], [11, 11, 11]]);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    let block = &r["blocked_by"];
    assert_eq!((&r["result"], &block["b"], &block["exact"]), (&json!("blocked"), &json!(mesh), &json!(false)), "{r}");
    let hit = post_met_at();
    assert!(near(&block["at"], hit, 0.1), "{hit}: {r}");
}

/// An open surface across the way, or far from it: `across` is a wall of no thickness at x = 10, from
/// y = 5 to 20 and z = 0 to 20, which the rod's end goes through in its turn.
fn wall(s: &mut Session, x: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": "Wall"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    let r = run(s, "sketch.line", json!({"points": [[x, 5], [x, 20]], "infer": false}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"distance": 20, "curves": [r["curves"][0]], "body_name": "Sheet"}));
    run(s, "component.activate", json!({"component": 0}));
}

/// An open surface counts only where the way can come to it, and is never passed as clear there: the
/// pair is told, as what stops the rod or as one that could not be measured.
#[test]
fn an_open_surface_counts_only_in_the_way() {
    let mut s = gate(12.0);
    wall(&mut s, 500.0);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    assert_eq!((&r["result"], r.get("unchecked"), &r["unsettled"]), (&json!("free"), None, &json!([])), "{r}");
    let mut s = gate(12.0);
    wall(&mut s, 10.0);
    let r = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": turned_route()}));
    let stopped = r["blocked_by"]["b"] == "Sheet";
    let open = r["unchecked"].as_array().is_some_and(|list| list.iter().any(|p| p["a"] == "Bar" && p["b"] == "Sheet"));
    assert!(r["result"] != "free" && (stopped || open), "{r}");
}

/// `against` and `exclude_pairs` limit what is checked, and the reply says that something was left out.
#[test]
fn the_pairs_can_be_limited() {
    let mut s = gate(12.0);
    part(&mut s, "Post", "Pin", [2.0, 2.0, 4.0], [9.0, 9.0, 7.0]);
    let call = |key: &str, v: Value| {
        let mut call = json!({"occurrences": ["Rod"], "route": turned_route()});
        call[key] = v;
        call
    };
    assert_eq!(run(&mut s, PATH, call("against", json!(["Pin"])))["result"], "blocked");
    assert_eq!(run(&mut s, PATH, call("against", json!(["Gate"])))["result"], "free");
    let post = occurrence(&s, "Post");
    for pair in [json!(["Rod", "Post"]), json!(["Pin", "Bar"]), json!([post, "Bar"])] {
        let r = run(&mut s, PATH, call("exclude_pairs", json!([pair])));
        assert!(r["result"] == "free" && r["checked"].as_str().unwrap().contains("exclude_pairs"), "{pair}: {r}");
    }
}

/// What is in a part goes with it, and naming both is naming the one.
#[test]
fn a_part_takes_what_is_in_it_along() {
    let mut s = gate(12.0);
    let rod = occurrence(&s, "Rod");
    run(&mut s, "component.activate", json!({"component": "Rod"}));
    run(&mut s, "component.create", json!({"name": "Knob"}));
    // A knob on the rod's end, 12 mm wide across it: with it the rod does not fit the gap.
    solid(&mut s, "Ball", [2.0, 12.5, 2.0], [15.0, -6.25, 8.0]);
    run(&mut s, "component.activate", json!({"component": 0}));
    for occurrences in [json!([rod]), json!(["Rod", "Knob"])] {
        let r = run(&mut s, PATH, json!({"occurrences": occurrences, "route": turned_route()}));
        assert_eq!(
            (&r["result"], &r["blocked_by"]["a"], &r["occurrences"]),
            (&json!("blocked"), &json!("Ball"), &json!([{"id": rod, "name": "Rod:1"}])),
            "{r}"
        );
        assert!(near(&r["blocked_by"]["travelled"], 4.0, TOLERANCE), "{r}");
    }
}

/// A search for the way through the gate, down: from quarter turns about the Z axis either way and a move
/// of 16 mm down.
fn sought() -> Value {
    json!({
        "occurrences": ["Rod"], "out": [0, 0, -1],
        "legs": [{"turn": 90, "axis": [0, 0, 1]}, {"turn": -90, "axis": [0, 0, 1]}, {"move": [0, 0, -16]}]
    })
}

/// A pair declared intended is not checked: the rod goes straight down through the gate, and the search says
/// on which pairs that rests, as the check of its route does. So it does with the pairs of the call.
#[test]
fn a_search_names_the_pairs_it_left_out() {
    let mut s = gate(12.0);
    for side in ["Left", "Right"] {
        run(&mut s, "assembly.intended_contact.add", json!({"a": "Bar", "b": side, "reason": "a press fit"}));
    }
    let mut call = sought();
    call["legs"] = json!([{"move": [0, 0, -16]}]);
    let r = run(&mut s, FIND, call.clone());
    assert_eq!((&r["result"], &r["route"]), (&json!("found"), &call["legs"]), "{r}");
    let played = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": r["route"]}));
    assert_eq!((&r["intended"], r["intended"].as_array().map(Vec::len)), (&played["intended"], Some(2)), "{r}");
    let says = |r: &Value, what: &str| r["checked"].as_str().unwrap().contains(&format!("The pairs in `{what}` were not checked"));
    assert!(says(&r, "intended") && !says(&r, "exclude_pairs"), "{r}");
    let mut s = gate(12.0);
    call["exclude_pairs"] = json!([["Rod", "Gate"]]);
    let r = run(&mut s, FIND, call);
    assert!(r["result"] == "found" && r["intended"].is_null() && says(&r, "exclude_pairs") && !says(&r, "intended"), "{r}");
}

/// The shortest way down through the gate is a quarter turn and then the move. The search finds it: at
/// the start both turns are free and the move is stopped; from the first turn, another one is free and
/// the move is, which makes five legs. The route is one that `inspect.removal_path` takes and finds free.
#[test]
fn a_search_finds_the_shortest_route_out() {
    let mut s = gate(12.0);
    s.param_check = ParamCheck::Strict;
    let before = (s.doc.to_json(), s.undo.len());
    let r = run(&mut s, FIND, sought());
    assert_eq!((&r["result"], &r["route"]), (&json!("found"), &json!([{"turn": 90, "axis": [0, 0, 1]}, {"move": [0, 0, -16]}])), "{r}");
    assert_eq!((&r["legs_checked"], &r["legs_blocked"], &r["legs_unsettled"]), (&json!(5), &json!(1), &json!(0)), "{r}");
    assert!(near(&r["min_clearance"]["distance"], 2.0, TOLERANCE) && r["min_clearance"]["leg"] == 2, "{r}");
    let checked = run(&mut s, PATH, json!({"occurrences": ["Rod"], "route": r["route"]}));
    assert_eq!(checked["result"], "free", "{checked}");
    // Up it is out as soon as it is past the gate, and that it is from the start.
    let mut up = sought();
    up["out"] = json!([0, 0, 1]);
    let r = run(&mut s, FIND, up);
    assert_eq!((&r["result"], &r["route"], &r["legs_checked"]), (&json!("found"), &json!([]), &json!(0)), "{r}");
    assert_eq!(before, (s.doc.to_json(), s.undo.len()));
}

/// A search that comes to its end without a route does not say that there is none: not where the legs
/// are used up, nor where they are too few, nor where the time is up.
#[test]
fn a_search_that_finds_nothing_is_undecided() {
    // In a gap of 7 mm there is no way for the rod with these legs.
    let mut s = gate(7.0);
    let r = run(&mut s, FIND, sought());
    assert_eq!((&r["result"], &r["route"], &r["min_clearance"]), (&json!("undecided"), &Value::Null, &Value::Null), "{r}");
    assert!(r["checked"].as_str().unwrap().contains("not a proof"), "{r}");
    let mut s = gate(12.0);
    let mut short = sought();
    short["max_legs"] = json!(1);
    let r = run(&mut s, FIND, short);
    assert_eq!((&r["result"], &r["legs_checked"]), (&json!("undecided"), &json!(3)), "{r}");
    let mut hurried = sought();
    hurried["budget_s"] = json!(1e-9);
    let r = run(&mut s, FIND, hurried);
    assert!(r["result"] == "undecided" && r["checked"].as_str().unwrap().contains("time ran out"), "{r}");
}

/// A search keeps to what the check keeps to: grounded parts, joints, and what it is told to leave out.
#[test]
fn a_search_moves_no_fixed_part_and_refuses_bad_calls() {
    let mut s = gate(12.0);
    let with = |k: &str, v: Value| {
        let mut p = sought();
        p[k] = v;
        p
    };
    let e = s.execute(FIND, &with("occurrences", json!(["Gate"]))).unwrap_err().to_string();
    assert!(e.contains(FIND) && e.contains("grounded"), "{e}");
    let cases = [
        ("no legs", with("legs", json!([]))),
        ("too many legs", with("legs", json!(vec![json!({"move": [0, 0, 1]}); 25]))),
        ("a leg that is neither", with("legs", json!([{}]))),
        ("no way out", with("out", json!(null))),
        ("a zero way out", with("out", json!([0, 0, 0]))),
        ("no legs at all", with("max_legs", json!(0))),
        ("too long a route", with("max_legs", json!(11))),
        ("a part of a leg", with("max_legs", json!(1.5))),
        ("no time", with("budget_s", json!(0))),
    ];
    for (why, p) in cases {
        for check in [ParamCheck::Off, ParamCheck::Strict] {
            s.param_check = check;
            assert!(s.execute(FIND, &p).is_err(), "{why}: {p}");
        }
    }
    s.param_check = ParamCheck::Off;
    let (gate, rod) = (occurrence(&s, "Gate"), occurrence(&s, "Rod"));
    joined(&mut s, "revolute", "Hinge", [gate, rod], json!({"point": [0, 0, 6], "z": [0, 0, 1]}));
    let r = run(&mut s, FIND, sought());
    assert_eq!((&r["result"], &r["kept_joints"][0]["name"]), (&json!("undecided"), &json!("Hinge")), "the hinge keeps the rod up: {r}");
    assert_eq!(run(&mut s, FIND, with("release", json!(["Hinge"])))["result"], "found");
}

#[test]
fn a_full_call_passes_the_strict_contract() {
    let mut s = gate(12.0);
    s.param_check = ParamCheck::Strict;
    let rod = occurrence(&s, "Rod");
    let r = run(
        &mut s,
        PATH,
        json!({
            "occurrences": [rod], "reverse": false, "against": ["Left", "Right"], "exclude_pairs": [], "release": [], "clearance": 0.5,
            "gap_tolerance": 0.05, "budget_s": 30, "basis": null,
            "route": [
                {"turn": 90, "axis": {"x": 0, "y": 0, "z": 1}, "pivot": [0, 0, 0], "frame": "world"},
                {"move": {"x": 0, "y": 0, "z": -16}, "frame": "Gate"}
            ]
        }),
    );
    assert_eq!(r["result"], "free", "{r}");
}

#[test]
fn bad_calls_are_refused() {
    let mut s = gate(12.0);
    let ok = json!({"occurrences": ["Rod"], "route": [{"move": [0, 0, 1]}]});
    run(&mut s, PATH, ok.clone());
    let with = |k: &str, v: Value| {
        let mut p = ok.clone();
        p[k] = v;
        p
    };
    let point = |v: Value| with("route", json!([v]));
    let cases = [
        ("no occurrences", with("occurrences", json!([]))),
        ("occurrences that are no list", with("occurrences", json!("Rod"))),
        ("an unknown occurrence", with("occurrences", json!(["Nope"]))),
        ("no route", with("route", json!(null))),
        ("an empty route", with("route", json!([]))),
        ("a route that is too long", with("route", json!(vec![json!({"move": [0, 0, 1]}); 101]))),
        ("a waypoint that is neither", point(json!({}))),
        ("a waypoint that is both", point(json!({"move": [0, 0, 1], "turn": 90, "axis": [0, 0, 1]}))),
        ("a move with an axis", point(json!({"move": [0, 0, 1], "axis": [0, 0, 1]}))),
        ("a move with a pivot", point(json!({"move": [0, 0, 1], "pivot": [0, 0, 1]}))),
        ("a turn without an axis", point(json!({"turn": 90}))),
        ("a turn about nothing", point(json!({"turn": 90, "axis": [0, 0, 0]}))),
        ("a turn by 0", point(json!({"turn": 0, "axis": [0, 0, 1]}))),
        ("more than a full turn", point(json!({"turn": 361, "axis": [0, 0, 1]}))),
        ("a turn that is not a number", point(json!({"turn": "90", "axis": [0, 0, 1]}))),
        ("a move by nothing", point(json!({"move": [0, 0, 0]}))),
        ("a move that is not a vector", point(json!({"move": "down"}))),
        ("an unknown frame", point(json!({"move": [0, 0, 1], "frame": "Nope"}))),
        ("an unknown key of a waypoint", point(json!({"move": [0, 0, 1], "speed": 1}))),
        ("an unknown against", with("against", json!(["Nope"]))),
        ("an unknown excluded body", with("exclude_pairs", json!([["Rod", "Nope"]]))),
        ("an excluded pair of three", with("exclude_pairs", json!([["Rod", "Gate", "Gate"]]))),
        ("an unknown joint", with("release", json!(["Nope"]))),
        ("a negative clearance", with("clearance", json!(-1))),
        ("a gap tolerance of 0", with("gap_tolerance", json!(0))),
        ("no time", with("budget_s", json!(0))),
        ("too much time", with("budget_s", json!(1e9))),
        ("a reverse that is not a flag", with("reverse", json!("yes"))),
        ("a basis that is no text", with("basis", json!(1))),
    ];
    for (why, p) in cases {
        for check in [ParamCheck::Off, ParamCheck::Strict] {
            s.param_check = check;
            assert!(s.execute(PATH, &p).is_err(), "{why}: {p}");
        }
    }
}
