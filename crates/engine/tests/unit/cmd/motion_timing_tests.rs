use serde_json::{Value, json};

use crate::Session;
use crate::schema::ParamCheck;

const TIMING: &str = "inspect.motion_timing";
/// A `budget_s` that is over as the call starts, whatever the clock does: no whole nanosecond.
const NO_TIME: f64 = f64::MIN_POSITIVE;
const DELAY: &str = "inspect.find_motion_delay";
/// `gap_tolerance` when it is left out (mm).
const TOLERANCE: f64 = 0.01;
/// How fast the two cubes go (mm/s): 20 mm in 4 s.
const PACE: f64 = 5.0;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, id: &str, p: &Value) -> String {
    match s.execute(id, p) {
        Ok(v) => panic!("{p} should be refused: {v}"),
        Err(e) => e.to_string(),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn near(got: &Value, want: f64, by: f64) -> bool {
    (f(got) - want).abs() <= by
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

/// A component with one box of `size` around `middle`.
fn part(s: &mut Session, component: &str, body: &str, size: [f64; 3], middle: [f64; 3]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    let corner: Vec<f64> = middle.iter().zip(size).map(|(m, l)| m - l / 2.0).collect();
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": body}));
    run(s, "component.activate", json!({"component": 0}));
}

/// Joins two parts where they stand.
fn joined(s: &mut Session, kind: &str, name: &str, [a, b]: [&str; 2], at: Value) {
    let before = placements(s);
    let (a, b) = (occurrence(s, a), occurrence(s, b));
    run(s, "joint.as_built", json!({"type": kind, "a": a, "b": b, "at": at, "name": name}));
    assert_eq!(before, placements(s), "{name} moves nothing");
}

fn placements(s: &Session) -> Vec<solidcraft_doc::Mat> {
    s.doc.occurrences.iter().map(|o| o.transform).collect()
}

/// Two cubes of 2 mm, `Block` around (-10, 0, 1) and `Shield` around (0, -10, 1), over a plate that is
/// grounded and 11 mm below them. The way of each crosses that of the other at the origin.
fn crossing() -> Session {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [40.0, 40.0, 2.0], [0.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [-10.0, 0.0, 1.0]);
    part(&mut s, "Guard", "Shield", [2.0; 3], [0.0, -10.0, 1.0]);
    s
}

fn slide() -> Value {
    json!({"name": "slide", "occurrences": ["Slide"], "route": [{"move": [20, 0, 0]}], "durations": [4]})
}

fn guard() -> Value {
    json!({"name": "guard", "occurrences": ["Guard"], "route": [{"move": [0, 20, 0]}], "durations": [4]})
}

/// The one schedule of the reply.
fn only(r: &Value) -> &Value {
    let schedules = r["schedules"].as_array().unwrap();
    assert_eq!(schedules.len(), 1, "{r}");
    &schedules[0]
}

fn results(schedule: &Value) -> Vec<&str> {
    schedule["intervals"].as_array().unwrap().iter().map(|row| row["result"].as_str().unwrap()).collect()
}

/// Both start at 0 at 5 mm/s. The cubes overlap while the middle of each is less than 2 mm from the
/// origin: from (10 - 2) / 5 = 1.6 s. After half the time they are in the same place and share all of
/// their 8 mm³, and at both ends they are clear of each other, which is not enough.
#[test]
fn two_that_cross_at_the_same_time_meet() {
    let mut s = crossing();
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()]}));
    assert_eq!((before, undo), (s.doc.to_json(), s.undo.len()), "nothing of the design changed");
    let one = only(&r);
    assert_eq!((&one["result"], &one["name"], &one["duration"]), (&json!("blocked"), &json!("schedule 1"), &json!(4.0)), "{r}");
    let clash = &one["blocked_by"];
    let pair = (&clash["a"], &clash["b"], &clash["movers"], &clash["exact"]);
    assert_eq!(pair, (&json!("Block"), &json!("Shield"), &json!(["slide", "guard"]), &json!(true)), "{r}");
    let by = TOLERANCE / PACE;
    assert!(near(&clash["at"], 1.6, by) && near(&clash["clear_to"], 1.6, by) && f(&clash["clear_to"]) < f(&clash["at"]), "{r}");
    assert_eq!((&one["unsettled"], &one["min_clearance"], results(one)), (&json!([]), &Value::Null, vec!["blocked"]), "{r}");
    // The pose is what the design is put to: both 8 mm on their way. Put on to the middle, the cubes share 8 mm³.
    let parts = clash["pose"]["occurrences"].as_array().unwrap();
    assert_eq!(parts.iter().map(|o| &o["name"]).collect::<Vec<_>>(), ["Slide:1", "Guard:1"], "{r}");
    for (part, axis) in parts.iter().zip([0, 1]) {
        assert!(near(&part["moved"]["matrix"][axis][3], 8.0, TOLERANCE), "{part}");
        run(&mut s, "occurrence.move", json!({"occurrence": part["id"], "matrix": part["moved"]["matrix"], "space": "world"}));
    }
    run(&mut s, "occurrence.move", json!({"occurrence": parts[0]["id"], "translate": [2, 0, 0], "space": "world"}));
    run(&mut s, "occurrence.move", json!({"occurrence": parts[1]["id"], "translate": [0, 2, 0], "space": "world"}));
    let shared = run(&mut s, "inspect.interference", json!({}));
    assert!(near(&shared["interferences"][0]["volume_mm3"], 8.0, 0.1), "{shared}");
}

/// One after the other they pass: while one crosses, the other stands 10 mm from the crossing, 8 mm clear.
/// The reply says which times were followed, and with what.
#[test]
fn one_after_the_other_they_pass() {
    let mut s = crossing();
    let schedules = json!([{"name": "one by one", "timing": [{"mover": "guard", "after": "slide"}]}]);
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": schedules}));
    let one = only(&r);
    assert_eq!((&one["result"], &one["duration"], &one["blocked_by"]), (&json!("free"), &json!(8.0), &Value::Null), "{r}");
    let rows = one["intervals"].as_array().unwrap();
    let told: Vec<Value> = rows.iter().map(|row| json!([row["from"], row["to"], row["moving"], row["result"]])).collect();
    let first = json!([0.0, 4.0, [{"mover": "slide", "leg": 1}], "free"]);
    assert_eq!(told, [first, json!([4.0, 8.0, [{"mover": "guard", "leg": 1}], "free"])], "{r}");
    assert!(rows.iter().all(|row| row["sample_step"].is_null() && near(&row["min_clearance"], 8.0, TOLERANCE)), "{r}");
    let least = &one["min_clearance"];
    assert!(near(&least["distance"], 8.0, TOLERANCE) && f(&least["at_least"]) >= 8.0 - TOLERANCE, "{r}");
    assert!(one["conditions"].is_null() && r["movers"].as_array().unwrap().iter().all(|m| m["followed"] == true), "{r}");
}

/// The slide has left the crossing 2.4 s after its start, and the guard comes to it 1.6 s after its own:
/// with a delay of 0.8 s they pass corner by corner. A little less and they meet, from when the guard gets
/// there to when the slide leaves. Alternatives of one call each have their own result.
#[test]
fn a_delay_is_just_too_short_or_just_long_enough() {
    let mut s = crossing();
    let delayed = |by: f64| json!({"name": format!("{by} s"), "timing": [{"mover": "guard", "start": by}]});
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": [delayed(0.79), delayed(0.81), delayed(0.4)]}));
    let schedules = r["schedules"].as_array().unwrap();
    let told: Vec<_> = schedules.iter().map(|one| (one["name"].as_str().unwrap(), one["result"].as_str().unwrap())).collect();
    assert_eq!(told, [("0.79 s", "blocked"), ("0.81 s", "free"), ("0.4 s", "blocked")], "{r}");
    let at = &schedules[0]["blocked_by"]["at"];
    assert!((2.39..=2.4).contains(&f(at)), "{r}");
    assert!(near(&schedules[2]["blocked_by"]["at"], 2.0, TOLERANCE / PACE), "{r}");
    // The guard is 0.05 mm late for the corner: 0.81 s less 0.8 s at 5 mm/s.
    let least = f(&schedules[1]["min_clearance"]["distance"]);
    assert!(least > 0.0 && least < 0.05, "{r}");
    assert_eq!(results(&schedules[1]), ["free", "free", "free"], "{r}");
}

/// The slide goes 8 mm, waits for 5 s with its front at x = -1, and goes on. The guard, 2 mm wide, passes
/// along that front meanwhile: a touch is no overlap, but with a clearance it is too close.
#[test]
fn a_wait_lets_the_other_pass() {
    let mut s = crossing();
    let mut slide = slide();
    slide["route"] = json!([{"move": [8, 0, 0]}, {"move": [12, 0, 0]}]);
    slide["durations"] = json!([1.6, 2.4]);
    let mut call =
        json!({"movers": [slide, guard()], "schedules": [{"timing": [{"mover": "slide", "dwell": [5]}, {"mover": "guard", "start": 1.6}]}]});
    let r = run(&mut s, TIMING, call.clone());
    assert_eq!((&only(&r)["result"], &only(&r)["duration"]), (&json!("free"), &json!(9.0)), "{r}");
    assert!(near(&only(&r)["min_clearance"]["distance"], 0.0, 1e-9), "{r}");
    // 0.5 mm apart is asked for: the guard comes that near to the corner (-1, -1) of the slide from below,
    // its top at y = -9 + 5 t, once that is at -1.5: after 1.5 s of its own.
    call["clearance"] = json!(0.5);
    let r = run(&mut s, TIMING, call.clone());
    assert_eq!(only(&r)["result"], "blocked", "{r}");
    assert!(near(&only(&r)["blocked_by"]["at"], 1.6 + 1.5, 0.02), "{r}");
    // After a wait of 1 s it goes on at 2.6 s and is in the crossing for 0.8 s, up to 3.4 s. The guard gets
    // there 1.6 s after its start, at 3.2 s.
    call["clearance"] = json!(0);
    call["schedules"][0]["timing"][0]["dwell"] = json!([1]);
    let r = run(&mut s, TIMING, call);
    assert!(near(&only(&r)["blocked_by"]["at"], 3.2, TOLERANCE / PACE), "{r}");
}

/// A guard on a slider, from 0 to `most` mm along Y.
fn guard_on_a_slider(most: f64) -> Session {
    let mut s = crossing();
    joined(&mut s, "slider", "Rail", ["Base", "Guard"], json!({"point": [0, -10, 1], "z": [0, 1, 0]}));
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": 0, "max": most}));
    s
}

/// A guard is parked by the joint it is on, at a value inside its limits, and held there: that is told as a
/// condition, and the design is as it was. Parked in the way it stops the slide; outside its travel the
/// schedule is rejected and the others are checked.
#[test]
fn a_guard_is_parked_where_its_joint_lets_it() {
    let mut s = guard_on_a_slider(20.0);
    let before = s.doc.to_json();
    let movers = json!([slide(), {"name": "guard", "joint": "Rail"}]);
    let parked = |at: f64| json!({"name": format!("{at}"), "timing": [{"mover": "guard", "park_at": at}]});
    let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": [parked(20.0), parked(10.0), parked(25.0), parked(0.0)]}));
    assert_eq!(before, s.doc.to_json());
    let schedules = r["schedules"].as_array().unwrap();
    assert_eq!(schedules.iter().map(|one| &one["result"]).collect::<Vec<_>>(), ["free", "blocked", "rejected", "free"], "{r}");
    let condition = &schedules[0]["conditions"][0];
    let told = (&condition["mover"], &condition["joint"]["name"], &condition["value"], &condition["unit"]);
    assert_eq!(told, (&json!("guard"), &json!("Rail"), &json!(20.0), &json!("mm")), "{r}");
    assert!(condition["reason"].as_str().unwrap().contains("the way there was not checked"), "{r}");
    assert!(!schedules[3]["conditions"][0]["reason"].as_str().unwrap().contains("the way there"), "{r}");
    // In the middle of the crossing it is met by the slide's front after 10 - 2 = 8 mm.
    let clash = &schedules[1]["blocked_by"];
    assert!(near(&clash["at"], 1.6, TOLERANCE / PACE), "{r}");
    assert!(near(&clash["pose"]["joints"][0]["values"][0], 10.0, 1e-9), "{r}");
    let why = schedules[2]["rejected"].as_str().unwrap();
    assert!(why.contains("Rail") && why.contains("25") && why.contains("from 0 to 20"), "{r}");
    assert_eq!((&schedules[2]["intervals"], &schedules[2]["blocked_by"]), (&json!([]), &Value::Null), "{r}");
    // The travel allowed may be narrower than the limits, never wider.
    for (within, wanted) in [([0, 15], "rejected"), ([-50, 50], "free")] {
        let movers = json!([slide(), {"name": "guard", "joint": "Rail", "within": within}]);
        let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": [parked(20.0)]}));
        assert_eq!(only(&r)["result"], wanted, "{r}");
    }
    // A travel of less than 1 mm still tells what the joint moves.
    let movers = json!([slide(), {"name": "guard", "joint": "Rail", "within": [0, 0.5]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": [parked(0.0)]}));
    assert_eq!((&only(&r)["result"], &r["movers"][1]["occurrences"][0]["name"]), (&json!("free"), &json!("Guard:1")), "{r}");
    let r = refused(&mut s, TIMING, &json!({"movers": [{"name": "guard", "joint": "Rail", "values": [25], "durations": [1]}]}));
    assert!(r.contains("Rail") && r.contains("from 0 to 20"), "{r}");
}

/// Driven by its joint the guard goes the same way as on its route, and is followed as exactly: the same
/// time, with the joint's value there.
#[test]
fn a_guard_on_a_joint_is_followed_like_one_on_a_route() {
    let mut s = guard_on_a_slider(20.0);
    let driven = json!({"name": "guard", "joint": "Rail", "values": [20], "durations": [4]});
    let schedules = json!([{}, {"timing": [{"mover": "slide", "after": "guard"}]}]);
    let r = run(&mut s, TIMING, json!({"movers": [slide(), driven], "schedules": schedules}));
    let info = &r["movers"][1];
    let rail = &info["joint"];
    assert_eq!((&info["followed"], &rail["name"], &info["occurrences"][0]["name"]), (&json!(true), &json!("Rail"), &json!("Guard:1")), "{r}");
    let (first, second) = (&r["schedules"][0], &r["schedules"][1]);
    assert_eq!((&first["result"], &second["result"]), (&json!("blocked"), &json!("free")), "{r}");
    let clash = &first["blocked_by"];
    assert!(near(&clash["at"], 1.6, TOLERANCE / PACE), "{r}");
    assert_eq!(clash["pose"]["joints"][0]["id"], rail["id"], "{r}");
    assert!(near(&clash["pose"]["joints"][0]["values"][0], 8.0, TOLERANCE), "{r}");
    // Replayed, the joint puts the guard where the pose has it.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": clash["pose"]["joints"][0]["values"][0]}));
    let guard = s.doc.occurrences.iter().find(|o| o.name == "Guard:1").unwrap();
    assert!(near(&clash["pose"]["occurrences"][1]["moved"]["matrix"][1][3], guard.transform[3][1], 1e-6), "{r}");
}

/// A bar turns with its joint about the Z axis at 10 degrees a second, its leading side 1 mm from the axis.
/// A cube comes towards the axis along X at 1 mm/s, the corner that the side reaches first being (14 - t, 9):
/// they meet when that corner is 1 mm from the bar's middle line, -(14 - t) sin(10 t) + 9 cos(10 t) = 1. Both
/// ends of the clock are clear: the cube behind the bar's far end at first, the bar past it at last.
#[test]
fn a_turning_guard_meets_the_slide_on_its_way() {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [40.0, 40.0, 2.0], [0.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [13.0, 10.0, 1.0]);
    part(&mut s, "Guard", "Bar", [40.0, 2.0, 2.0], [0.0, 0.0, 1.0]);
    joined(&mut s, "revolute", "Hinge", ["Base", "Guard"], json!({"point": [0, 0, 1], "z": [0, 0, 1]}));
    let gap = |t: f64| {
        let angle = (10.0 * t).to_radians();
        -(14.0 - t) * cad_geom::det::sin(angle) + 9.0 * cad_geom::det::cos(angle) - 1.0
    };
    let (mut clear, mut close) = (0.0, 5.0);
    assert!(gap(clear) > 0.0 && gap(close) < 0.0);
    for _ in 0..60 {
        let middle = (clear + close) / 2.0;
        if gap(middle) > 0.0 { clear = middle } else { close = middle }
    }
    let movers = json!([
        {"name": "slide", "occurrences": ["Slide"], "route": [{"move": [-9, 0, 0]}], "durations": [9]},
        {"name": "guard", "joint": "Hinge", "values": [90], "durations": [9]}
    ]);
    let r = run(&mut s, TIMING, json!({"movers": movers}));
    let one = only(&r);
    assert_eq!((&one["result"], &r["movers"][1]["followed"]), (&json!("blocked"), &json!(true)), "{r}");
    let clash = &one["blocked_by"];
    // The corner goes 1 mm a second and the side some 2 mm: what is known to 0.01 mm is known to 0.01 s.
    assert!(near(&clash["at"], close, 0.01), "{close}: {r}");
    let hinge = clash["pose"]["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Hinge").unwrap();
    assert!(near(&hinge["values"][0], 10.0 * f(&clash["at"]), 1e-6), "{r}");
    // Turned first, it is out of the way: the cube ends at x = 3 to 5, and the bar is 1 mm wide each way.
    let first = json!([{"timing": [{"mover": "slide", "park_after": 0}]}, {"timing": [{"mover": "guard", "park_at": 90}]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": first}));
    assert_eq!(r["schedules"][1]["result"], "free", "{r}");
    assert!(near(&r["schedules"][1]["min_clearance"]["distance"], 2.0, TOLERANCE), "{r}");
    assert_eq!(r["schedules"][0]["result"], "blocked", "{r}");
    assert_eq!(r["schedules"][0]["conditions"][0]["mover"], "slide", "{r}");
}

/// Two joints that a motion link ties to each other are told by the solver only: nothing is known between the
/// times it is asked for, so a schedule in which nothing meets is `sampled`, and says how far apart the
/// samples are. One that meets is found at a sample.
#[test]
fn a_linked_guard_is_sampled_and_never_free() {
    let mut s = guard_on_a_slider(20.0);
    part(&mut s, "Follower", "Flag", [2.0; 3], [15.0, -10.0, 1.0]);
    joined(&mut s, "slider", "Second", ["Base", "Follower"], json!({"point": [15, -10, 1], "z": [0, 1, 0]}));
    run(&mut s, "joint.motion_link", json!({"a": "Rail", "b": "Second", "ratio": 1}));
    let movers = json!([slide(), {"name": "guard", "joint": "Rail", "values": [20], "durations": [4]}]);
    let schedules = json!([{}, {"timing": [{"mover": "slide", "after": "guard"}]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": schedules, "sample_step": 0.25}));
    assert_eq!((&r["movers"][1]["followed"], &r["movers"][0]["followed"]), (&json!(false), &json!(true)), "{r}");
    let (first, second) = (&r["schedules"][0], &r["schedules"][1]);
    // At 1.75 s, the first multiple of 0.25 s past 1.6 s.
    assert!(first["result"] == "blocked" && first["blocked_by"]["at"] == 1.75 && first["blocked_by"]["clear_to"] == 1.5, "{r}");
    let at: Vec<&str> = first["blocked_by"]["pose"]["joints"].as_array().unwrap().iter().map(|j| j["name"].as_str().unwrap()).collect();
    assert_eq!(at, ["Rail", "Second"], "{r}");
    assert_eq!((&second["result"], results(second)), (&json!("sampled"), vec!["sampled", "free"]), "{r}");
    assert!(near(&second["intervals"][0]["sample_step"], 0.25, 1e-9) && second["intervals"][1]["sample_step"].is_null(), "{r}");
    assert_eq!((&second["unsettled"], &second["min_clearance"]["at_least"]), (&json!([]), &json!(0.0)), "{r}");
    // Between two samples a pass is missed: that is why it is never `free`.
    let r = run(&mut s, TIMING, json!({"movers": movers, "sample_step": 4}));
    assert_eq!(only(&r)["result"], "sampled", "{r}");
    // A search cannot find a delay that is free with it.
    let r = run(&mut s, DELAY, json!({"movers": movers, "delayed": "slide", "to": 4, "step": 4, "sample_step": 0.25}));
    assert_eq!((&r["result"], &r["earliest"], &r["tried"][1]["result"]), (&json!("undecided"), &Value::Null, &json!("sampled")), "{r}");
}

/// A saved study is one of the movers: what it drives is sampled too, beside a slide that is followed.
#[test]
fn a_study_plays_on_the_same_clock() {
    let mut s = guard_on_a_slider(20.0);
    run(&mut s, "motion.study", json!({"name": "Open", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, 20]]}]}));
    let movers = json!([slide(), {"name": "guard", "study": "Open", "durations": [4]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "schedules": [{}, {"timing": [{"mover": "slide", "after": "guard"}]}], "sample_step": 0.5}));
    let (first, second) = (&r["schedules"][0], &r["schedules"][1]);
    // 1.6 s lies between the samples at 1.5 and 2 s.
    assert!(first["blocked_by"]["at"] == 2.0 && first["blocked_by"]["clear_to"] == 1.5, "{r}");
    assert_eq!((&second["result"], &r["movers"][1]["followed"]), (&json!("sampled"), &json!(false)), "{r}");
    // Nor is it `free` with nothing to run into: the joint is solved at the samples only.
    let r = run(&mut s, TIMING, json!({"movers": [movers[1]], "against": ["Shield"], "sample_step": 0.5}));
    assert_eq!((&only(&r)["result"], &only(&r)["intervals"][0]["sample_step"]), (&json!("sampled"), &json!(0.5)), "{r}");
}

/// A study may move something for a short while only: 10 mm out and back in 2 of its 100 steps, or by a formula in
/// one of them, whose ends are where the joint rests. One that moves nothing is refused.
#[test]
fn a_study_that_moves_for_a_short_while_moves_something() {
    let mut s = guard_on_a_slider(20.0);
    let flick = json!({"joint": "Rail", "points": [[0, 0], [1, 10], [2, 0], [100, 0]]});
    let formula = json!({"joint": "Rail", "points": [[0, 0], [50, 0], [51, 0], [100, 0]], "curves": [null, "40 mm * t * (1 - t)", null]});
    let still = json!({"joint": "Rail", "points": [[0, 0], [100, 0]]});
    for (name, key) in [("Flick", flick), ("Formula", formula), ("Still", still)] {
        run(&mut s, "motion.study", json!({"name": name, "steps": 100, "keys": [key]}));
    }
    let call = |study: &str| json!({"movers": [{"name": "guard", "study": study, "durations": [10]}], "sample_step": 0.05});
    for study in ["Flick", "Formula"] {
        let r = run(&mut s, TIMING, call(study));
        assert_eq!(only(&r)["result"], "sampled", "{r}");
    }
    assert!(refused(&mut s, TIMING, &call("Still")).contains("moves nothing"));
}

/// One joint has one value at a time: a study that keys the joint another mover drives would be overruled by it,
/// or overrule it, so the two are refused, as are two studies of the same joint.
#[test]
fn two_movers_do_not_drive_the_same_joint() {
    let mut s = guard_on_a_slider(20.0);
    for (name, to) in [("Open", 20), ("Ajar", 5)] {
        run(&mut s, "motion.study", json!({"name": name, "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, to]]}]}));
    }
    let study = |name: &str| json!({"name": name, "study": name, "durations": [4]});
    let driven = json!({"name": "guard", "joint": "Rail", "values": [20], "durations": [4]});
    for movers in [json!([driven, study("Open")]), json!([study("Open"), driven]), json!([study("Open"), study("Ajar")])] {
        let r = refused(&mut s, TIMING, &json!({"movers": movers}));
        assert!(r.contains("drive the same joint") && r.contains("Rail") && r.contains("`Open`"), "{r}");
    }
}

/// A route has to keep to the joints of its parts: the slide on a rail that ends after 6 mm is stopped there,
/// after 1.2 s, unless the joint is taken apart.
#[test]
fn a_joint_that_ends_stops_its_mover_in_time() {
    let mut s = crossing();
    joined(&mut s, "slider", "Track", ["Base", "Slide"], json!({"point": [-10, 0, 1], "z": [1, 0, 0]}));
    run(&mut s, "joint.limits", json!({"joint": "Track", "min": 0, "max": 6}));
    let schedules = json!([{"timing": [{"mover": "guard", "start": 10}]}]);
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": schedules}));
    let one = only(&r);
    let clash = &one["blocked_by"];
    assert_eq!((&one["result"], &clash["joint"]["name"], &clash["movers"]), (&json!("blocked"), &json!("Track"), &json!(["slide"])), "{r}");
    assert!(near(&clash["at"], 1.2, 1e-3) && near(&clash["pose"]["joints"][0]["values"][0], 6.0, 1e-3), "{r}");
    assert_eq!(results(one), ["blocked", "not_played", "not_played"], "{r}");
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": schedules, "release": ["Track"]}));
    assert_eq!((&only(&r)["result"], &r["released_joints"][0]["name"]), (&json!("free"), &json!("Track")), "{r}");
}

/// Parts are parked only where their joints let them be. On a rail that ends after 6 mm the slide is not parked
/// after 20 mm, nor beside the rail; before its first leg, or with the joint taken apart, it is. A hinge with a
/// travel of 270 degrees is not left at 300. Taken off the hinge, turned and put back, how far that has turned is
/// not known, so neither is whether it may stand there.
#[test]
fn parts_are_parked_where_their_joints_let_them() {
    let at = [-10, 0, 1];
    let parked = |route: Value, after: usize, release: Value| {
        let legs = route.as_array().unwrap().len();
        let movers = json!([{"name": "slide", "occurrences": ["Slide"], "route": route, "durations": vec![1; legs]}]);
        json!({"movers": movers, "release": release, "schedules": [{"timing": [{"mover": "slide", "park_after": after}]}]})
    };
    let mut s = crossing();
    joined(&mut s, "slider", "Track", ["Base", "Slide"], json!({"point": at, "z": [1, 0, 0]}));
    run(&mut s, "joint.limits", json!({"joint": "Track", "min": 0, "max": 6}));
    let (along, beside) = (json!([{"move": [20, 0, 0]}]), json!([{"move": [0, 5, 0]}]));
    for (route, after, release, wanted) in [
        (&along, 1, json!([]), "rejected"),
        (&beside, 1, json!([]), "rejected"),
        (&along, 0, json!([]), "free"),
        (&along, 1, json!(["Track"]), "free"),
    ] {
        let r = run(&mut s, TIMING, parked(route.clone(), after, release));
        assert_eq!(only(&r)["result"], wanted, "{r}");
        assert_eq!(only(&r)["rejected"].as_str().is_some_and(|why| why.contains("Track")), wanted == "rejected", "{r}");
    }
    let mut s = crossing();
    joined(&mut s, "revolute", "Hinge", ["Base", "Slide"], json!({"point": at, "z": [0, 0, 1]}));
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 270}));
    let turn = |by: i32| json!({"turn": by, "axis": [0, 0, 1], "pivot": at});
    let turned = json!([turn(200), turn(100)]);
    let off_and_on = json!([{"move": [0, 0, 5]}, turn(90), {"move": [0, 0, -5]}]);
    for (route, after, wanted) in [(&turned, 1, "free"), (&turned, 2, "rejected"), (&off_and_on, 1, "rejected"), (&off_and_on, 3, "undecided")] {
        let r = run(&mut s, TIMING, parked(route.clone(), after, json!([])));
        assert_eq!(only(&r)["result"], wanted, "{after}: {r}");
        assert_eq!(only(&r)["unsettled"][0]["joint"]["name"] == "Hinge", wanted == "undecided", "{r}");
    }
}

/// A slide that a rail ends after 1.2 s, and a guard that a motion link ties to another part, solved every second.
/// The guard goes through the slide's way at 40 mm/s: at 1 s its middle is at y = 1.5, beside the front of the
/// slide, which is 0.1 mm short of it then, and it is 7 mm past when the slide's front has gone over there. Where
/// the slide stops the guard is where it is at that time, and not where it was at 1 s.
#[test]
fn a_stop_between_two_samples_has_everything_where_it_is_then() {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [40.0, 40.0, 2.0], [0.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [-10.0, 0.0, 1.0]);
    part(&mut s, "Guard", "Shield", [2.0; 3], [-2.9, -38.5, 1.0]);
    part(&mut s, "Follower", "Flag", [2.0; 3], [15.0, -38.5, 1.0]);
    for (name, part, x, y, z) in
        [("Track", "Slide", -10.0, 0.0, [1, 0, 0]), ("Rail", "Guard", -2.9, -38.5, [0, 1, 0]), ("Second", "Follower", 15.0, -38.5, [0, 1, 0])]
    {
        joined(&mut s, "slider", name, ["Base", part], json!({"point": [x, y, 1], "z": z}));
    }
    run(&mut s, "joint.limits", json!({"joint": "Track", "min": 0, "max": 6}));
    run(&mut s, "joint.motion_link", json!({"a": "Rail", "b": "Second", "ratio": 1}));
    let movers = json!([slide(), {"name": "guard", "joint": "Rail", "values": [80], "durations": [2]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "sample_step": 1}));
    let clash = &only(&r)["blocked_by"];
    assert_eq!((&clash["joint"]["name"], &clash["b"], &r["movers"][1]["followed"]), (&json!("Track"), &Value::Null, &json!(false)), "{r}");
    assert!(near(&clash["at"], 1.2, 1e-3), "{r}");
    let guard = clash["pose"]["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Rail").unwrap();
    assert!(near(&guard["values"][0], 48.0, 0.05), "{r}");
}

/// What a hinge has turned by on one leg of a route counts on the next: with a travel of 270 degrees a part
/// that turned by 200 at 10 degrees a second gets 70 of the next 100, after 27 s, and the pose has the hinge
/// at 270 degrees and not at -90.
#[test]
fn a_hinge_counts_the_turns_of_a_route() {
    let mut s = crossing();
    joined(&mut s, "revolute", "Hinge", ["Base", "Slide"], json!({"point": [-10, 0, 1], "z": [0, 0, 1]}));
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": 0, "max": 270}));
    let route = json!([{"turn": 200, "axis": [0, 0, 1], "pivot": [-10, 0, 1]}, {"turn": 100, "axis": [0, 0, 1], "pivot": [-10, 0, 1]}]);
    let movers = json!([{"name": "slide", "occurrences": ["Slide"], "route": route, "durations": [20, 10]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers}));
    let clash = &only(&r)["blocked_by"];
    assert_eq!((results(only(&r)), &clash["joint"]["name"]), (vec!["free", "blocked"], &json!("Hinge")), "{r}");
    assert!(near(&clash["at"], 27.0, 1e-3) && near(&clash["pose"]["joints"][0]["values"][0], 270.0, 1e-2), "{r}");
}

/// What a drag shows for the moment is not the design, for the parts on a route and for those on a joint.
#[test]
fn what_a_drag_shows_changes_no_answer() {
    let mut s = guard_on_a_slider(20.0);
    let call = json!({"movers": [slide(), {"name": "guard", "joint": "Rail", "values": [20], "durations": [4]}]});
    let untimed = |mut r: Value| {
        r["elapsed_ms"] = Value::Null;
        r
    };
    let still = untimed(run(&mut s, TIMING, call.clone()));
    let (guard, mut shown) = s.doc.occurrences.iter().find(|o| o.name == "Guard:1").map(|o| (o.id, o.transform)).unwrap();
    shown[3][1] -= 100.0;
    s.drag_preview = Some(solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(guard, shown)].into() });
    assert_eq!(still, untimed(run(&mut s, TIMING, call)));
    assert_eq!(only(&still)["result"], "blocked");
}

/// A crank of 20 on (0, 0) and a rocker of the same length on (45, 0), tied by a rod of 45: a parallelogram.
/// Flat, at 0 and 180 degrees, it may go on as a parallelogram or cross over.
fn parallelogram() -> Session {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [80.0, 80.0, 2.0], [20.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [100.0, 0.0, 1.0]);
    part(&mut s, "Crank", "Arm", [2.0, 20.0, 2.0], [0.0, 10.0, 1.0]);
    part(&mut s, "Rod", "Link", [45.0, 2.0, 2.0], [22.5, 20.0, 4.0]);
    part(&mut s, "Rocker", "Lever", [2.0, 20.0, 2.0], [45.0, 10.0, 1.0]);
    let pin = |x: f64, y: f64| json!({"point": [x, y, 1], "z": [0, 0, 1]});
    joined(&mut s, "revolute", "Drive", ["Base", "Crank"], pin(0.0, 0.0));
    joined(&mut s, "revolute", "Pin 1", ["Crank", "Rod"], pin(0.0, 20.0));
    joined(&mut s, "revolute", "Pin 2", ["Rod", "Rocker"], pin(45.0, 20.0));
    joined(&mut s, "revolute", "Pivot", ["Base", "Rocker"], pin(45.0, 0.0));
    s
}

/// What a closed loop carries is sampled, each part by itself.
#[test]
fn a_closed_loop_is_sampled() {
    let mut s = parallelogram();
    let movers = |to: f64| {
        json!([
            {"name": "slide", "occurrences": ["Slide"], "route": [{"move": [0, 20, 0]}], "durations": [4]},
            {"name": "crank", "joint": "Drive", "values": [to], "durations": [4]}
        ])
    };
    let r = run(&mut s, TIMING, json!({"movers": movers(60.0), "sample_step": 0.5}));
    assert_eq!((&only(&r)["result"], &r["movers"][1]["followed"]), (&json!("sampled"), &json!(false)), "{r}");
    assert_eq!(r["movers"][1]["occurrences"].as_array().unwrap().len(), 3, "{r}");
    // A post beside the rocker's pivot, met by the rocker as it leans over to it: x from 34 to 36, y from 4 to
    // 6 at first. The rocker's side is 1 mm from its middle line, through (45, 0).
    part(&mut s, "Post", "Pin", [2.0, 2.0, 2.0], [35.0, 5.0, 1.0]);
    let r = run(&mut s, TIMING, json!({"movers": movers(80.0), "sample_step": 0.25}));
    let clash = &only(&r)["blocked_by"];
    assert_eq!((&clash["a"], &clash["b"], &clash["movers"]), (&json!("Lever"), &json!("Pin"), &json!(["crank"])), "{r}");
    // Its corner (36, 6) is 9 before and 6 above the pivot: met at an angle a from upright with
    // 9 cos a - 6 sin a = 1, at 51.99 degrees, that is after 2.5995 s: at the sample at 2.75 s.
    assert!(clash["at"] == 2.75 && clash["clear_to"] == 2.5, "{r}");
    // Flat, at 90 degrees, the loop may go on as a parallelogram or cross over. In steps of 42.5 degrees it is
    // followed past that. In one of 170 it closes the other way: that is told, and nothing is called clear.
    for (step, wanted) in [(1.0, "sampled"), (4.0, "undecided")] {
        let r = run(&mut s, TIMING, json!({"movers": movers(170.0), "sample_step": step, "against": ["Block"]}));
        assert_eq!(only(&r)["result"], wanted, "{r}");
        let told = only(&r)["unsettled"].as_array().unwrap();
        assert_eq!(told.len(), usize::from(wanted == "undecided"), "{r}");
        assert!(told.iter().all(|u| u["reason"].as_str().unwrap().contains("another way of closing a loop")), "{r}");
    }
}

/// A crank of 20 on (0, 0) and a rocker of 10 on (40, 0), both upright, tied by a rod of √1700 = 41.23. The
/// crank's tip is never farther from (40, 0) than rod and rocker reach: (√1700 + 10)² = 2000 - 1600 cos a gives
/// a = 112.98 degrees from X, that is a turn by 22.98. On its way to 60 degrees in 4 s the loop locks after
/// 1.53 s, between the samples at 1.5 and 1.75 s. Parked past that it is not known to be anywhere.
#[test]
fn a_loop_that_locks_is_told() {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [80.0, 80.0, 2.0], [20.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [100.0, 0.0, 1.0]);
    part(&mut s, "Crank", "Arm", [2.0, 20.0, 2.0], [0.0, 10.0, 1.0]);
    part(&mut s, "Rod", "Link", [2.0, 2.0, 2.0], [20.0, 15.0, 6.0]);
    part(&mut s, "Rocker", "Lever", [2.0, 10.0, 2.0], [40.0, 5.0, 1.0]);
    let pin = |x: f64, y: f64| json!({"point": [x, y, 1], "z": [0, 0, 1]});
    for (name, sides, x, y) in [
        ("Drive", ["Base", "Crank"], 0.0, 0.0),
        ("Pin 1", ["Crank", "Rod"], 0.0, 20.0),
        ("Pin 2", ["Rod", "Rocker"], 40.0, 10.0),
        ("Pivot", ["Base", "Rocker"], 40.0, 0.0),
    ] {
        joined(&mut s, "revolute", name, sides, pin(x, y));
    }
    let movers = json!([slide(), {"name": "crank", "joint": "Drive", "values": [60], "durations": [4]}]);
    let schedules =
        json!([{"name": "driven"}, {"name": "parked", "timing": [{"mover": "crank", "park_at": 60}, {"mover": "slide", "park_after": 0}]}]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "sample_step": 0.25, "schedules": schedules}));
    let (driven, parked) = (&r["schedules"][0], &r["schedules"][1]);
    let clash = &driven["blocked_by"];
    assert_eq!((&driven["result"], &clash["joint"]["name"]), (&json!("blocked"), &json!("Drive")), "{r}");
    assert!(clash["clear_to"] == 1.5 && clash["at"] == 1.75, "{r}");
    // At 1.75 s there is no pose to give: the one at 1.5 s is, with its time. The crank has turned by 22.5 degrees.
    let crank = clash["pose"]["joints"].as_array().unwrap().iter().find(|j| j["name"] == "Drive").unwrap();
    assert!(clash["pose"]["at"] == 1.5 && near(&crank["values"][0], 22.5, 1e-6), "{r}");
    assert!(parked["result"] == "blocked" || parked["result"] == "undecided", "{r}");
    assert_eq!(parked["intervals"][0]["result"], "not_played", "{r}");
}

/// Two joints one on the other: the guard on its carriage. Moved one at a time each would have a way of its own;
/// together only the solver tells.
#[test]
fn a_guard_on_a_moving_carriage_is_solved_with_it() {
    let mut s = guard_on_a_slider(20.0);
    part(&mut s, "Tip", "Nose", [2.0; 3], [0.0, -10.0, 3.0]);
    joined(&mut s, "slider", "Lift", ["Guard", "Tip"], json!({"point": [0, -10, 3], "z": [0, 0, 1]}));
    let movers = json!([
        {"name": "carriage", "joint": "Rail", "values": [20], "durations": [4]},
        {"name": "tip", "joint": "Lift", "values": [5], "durations": [4]}
    ]);
    let r = run(&mut s, TIMING, json!({"movers": movers, "sample_step": 0.5}));
    assert!(r["movers"].as_array().unwrap().iter().all(|m| m["followed"] == false), "{r}");
    assert_eq!(only(&r)["result"], "sampled", "{r}");
    // The carriage by itself takes the tip along, and is followed.
    let r = run(&mut s, TIMING, json!({"movers": [{"name": "carriage", "joint": "Rail", "values": [20], "durations": [4]}]}));
    assert_eq!((&only(&r)["result"], &r["movers"][0]["followed"]), (&json!("free"), &json!(true)), "{r}");
}

/// The first delay that works, and the runs of those that do: the guard passes behind the slide from 0.8 s on.
/// None that works among those tried is no proof that there is none.
#[test]
fn a_search_finds_when_the_guard_may_start() {
    let mut s = crossing();
    let before = (s.doc.to_json(), s.undo.len());
    let r = run(&mut s, DELAY, json!({"movers": [slide(), guard()], "delayed": "guard", "to": 1.2, "step": 0.3}));
    let told: Vec<Value> = r["tried"].as_array().unwrap().iter().map(|t| t["result"].clone()).collect();
    assert_eq!(told, ["blocked", "blocked", "blocked", "free", "free"], "{r}");
    assert!(r["result"] == "found" && near(&r["earliest"], 0.9, 1e-9), "{r}");
    assert!(near(&r["free"][0][0], 0.9, 1e-9) && near(&r["free"][0][1], 1.2, 1e-9) && r["free"][1].is_null(), "{r}");
    assert_eq!((&r["schedule"]["result"], &r["not_tried"]), (&json!("free"), &Value::Null), "{r}");
    // With 0 s they meet at 1.6 s, and a guard that starts 0.6 s later gets there 0.6 s later.
    assert!(near(&r["tried"][0]["at"], 1.6, 0.002) && near(&r["tried"][2]["at"], 2.2, 0.002), "{r}");
    let r = run(&mut s, DELAY, json!({"movers": [slide(), guard()], "delayed": "guard", "to": 0.6, "step": 0.3}));
    assert_eq!((&r["result"], &r["earliest"], &r["schedule"]), (&json!("undecided"), &Value::Null, &Value::Null), "{r}");
    assert!(r["checked"].as_str().unwrap().contains("not a proof"), "{r}");
    let r = run(&mut s, DELAY, json!({"movers": [slide(), guard()], "delayed": "guard", "to": 1, "step": 0.1, "budget_s": NO_TIME}));
    assert_eq!((&r["result"], &r["not_tried"], &r["tried"]), (&json!("undecided"), &json!(11), &json!([])), "{r}");
    assert_eq!(before, (s.doc.to_json(), s.undo.len()));
}

/// When the time runs out nothing is called free.
#[test]
fn a_schedule_that_the_time_does_not_reach_is_undecided() {
    let mut s = crossing();
    let schedules = json!([{"timing": [{"mover": "guard", "after": "slide"}]}]);
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": schedules, "budget_s": NO_TIME}));
    let one = only(&r);
    assert_eq!((&one["result"], results(one)), (&json!("undecided"), vec!["undecided", "undecided"]), "{r}");
    assert!(one["unsettled"][0]["reason"].as_str().unwrap().contains("time ran out"), "{r}");
    // The same where the joints are solved.
    let mut s = guard_on_a_slider(20.0);
    run(&mut s, "motion.study", json!({"name": "Open", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, 20]]}]}));
    let r = run(&mut s, TIMING, json!({"movers": [{"name": "guard", "study": "Open", "durations": [4]}], "budget_s": NO_TIME}));
    assert_eq!(only(&r)["result"], "undecided", "{r}");
}

/// The time counts from the start of the call: once it has run out no joint is solved any more, neither to find
/// what a mover carries nor on the way to where the clock starts. How often a call asks whether it is cancelled
/// tells how much it did: a hundred values take it no more than one.
#[test]
fn no_joint_is_solved_once_the_time_is_out() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Default)]
    struct Count(AtomicUsize);
    impl solidcraft_kernel::watch::Watch for Count {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed);
            false
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let mut s = guard_on_a_slider(20.0);
    let mut asked = |id: &str, legs: u32| {
        let values: Vec<u32> = (0..legs).map(|k| 1 + k % 2).collect();
        let guard = json!({"name": "guard", "joint": "Rail", "values": values, "durations": vec![1; legs as usize]});
        let mut p = json!({"movers": [slide(), guard], "budget_s": NO_TIME});
        if id == DELAY {
            p["delayed"] = json!("slide");
            p["to"] = json!(1);
            p["step"] = json!(0.5);
        }
        let count = Arc::new(Count::default());
        let r = solidcraft_kernel::watch::watching(count.clone(), || s.execute(id, &p)).unwrap();
        let result = if id == DELAY { &r["result"] } else { &only(&r)["result"] };
        assert_eq!(result, "undecided", "{r}");
        // What moves is not known then, so neither is what the reply rests on.
        assert!(r["basis"].is_null(), "{r}");
        count.0.load(Ordering::Relaxed)
    };
    for id in [TIMING, DELAY] {
        let (one, many) = (asked(id, 1), asked(id, 100));
        assert!(many <= one + 5, "{id}: {one} for one value, {many} for a hundred");
    }
    // Nor for more values than a call may list.
    let guard = json!({"name": "guard", "joint": "Rail", "values": vec![1; 101], "durations": vec![1; 101]});
    let r = refused(&mut s, TIMING, &json!({"movers": [guard]}));
    assert!(r.contains("`values`") && r.contains("100"), "{r}");
}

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
    let mut s = guard_on_a_slider(20.0);
    let before = (s.doc.to_json(), s.undo.len(), placements(&s));
    let movers = json!([slide(), {"name": "guard", "joint": "Rail", "values": [20], "durations": [4]}]);
    let calls = [(TIMING, json!({"movers": movers})), (DELAY, json!({"movers": movers, "delayed": "guard", "to": 1, "step": 1}))];
    for (id, p) in calls {
        for checks in [0, 1, 3, 10, 30] {
            let r = solidcraft_kernel::watch::watching(Arc::new(After(AtomicUsize::new(checks))), || s.execute(id, &p));
            assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{id} after {checks} checks: {r:?}");
            assert_eq!(before, (s.doc.to_json(), s.undo.len(), placements(&s)), "{id} after {checks} checks");
        }
        run(&mut s, id, p);
    }
}

/// A reply holds for the same call as long as the design has what it rests on, also after it is saved and opened
/// again. Another time, another limit of the joint or a part put elsewhere ends that.
#[test]
fn a_reply_holds_until_the_timing_or_a_joint_changes() {
    let mut s = guard_on_a_slider(20.0);
    let guard = json!({"name": "guard", "joint": "Rail", "values": [20], "durations": [4]});
    let call = json!({"movers": [slide(), guard], "schedules": [{"timing": [{"mover": "guard", "start": 1}]}]});
    let r = run(&mut s, TIMING, call.clone());
    let basis = r["basis"].clone();
    assert!(only(&r)["result"] == "free" && basis.is_string() && r["holds"].is_null(), "{r}");
    let holds = |s: &mut Session, mut call: Value| {
        call["basis"] = basis.clone();
        let r = run(s, TIMING, call);
        assert_eq!((&r["schedules"], &r["measurements"]), (&json!([]), &json!(0)), "{r}");
        r["holds"].clone()
    };
    assert_eq!(holds(&mut s, call.clone()), true);
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut again = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert_eq!(holds(&mut again, call.clone()), true);
    let mut later = call.clone();
    later["schedules"][0]["timing"][0]["start"] = json!(1.5);
    assert_eq!(holds(&mut again, later), false);
    // The guard's travel ends before the way that was checked.
    run(&mut again, "joint.limits", json!({"joint": "Rail", "min": 0, "max": 21}));
    assert_eq!(holds(&mut again, call.clone()), false);
    run(&mut again, "joint.limits", json!({"joint": "Rail", "min": 0, "max": 20}));
    assert_eq!(holds(&mut again, call.clone()), true);
    run(&mut again, "occurrence.move", json!({"occurrence": "Slide", "translate": [0, 1, 0]}));
    assert_eq!(holds(&mut again, call), false);
}

/// What a study does may follow a parameter of the design, by the value of a key or by a formula between two: with
/// another value the study is another motion, and the reply to the one before no longer holds. So it is where a
/// name in the call now stands for something else.
#[test]
fn a_reply_ends_with_a_parameter_it_depends_on() {
    let mut s = guard_on_a_slider(20.0);
    run(&mut s, "parameters.add", json!({"name": "travel", "expression": "10 mm"}));
    let key = |name: &str, key: Value| json!({"name": name, "steps": 10, "keys": [key]});
    run(&mut s, "motion.study", key("By value", json!({"joint": "Rail", "points": [[0, 0], [10, "travel"]]})));
    run(&mut s, "motion.study", key("By formula", json!({"joint": "Rail", "points": [[0, 0], [10, 0]], "curves": ["travel * 4 * t * (1 - t)"]})));
    let call = |study: &str| json!({"movers": [{"name": "guard", "study": study, "durations": [4]}], "sample_step": 1});
    let basis = |s: &mut Session, call: &Value| run(s, TIMING, call.clone())["basis"].clone();
    let holds = |s: &mut Session, call: &Value, basis: &Value| {
        let mut call = call.clone();
        call["basis"] = basis.clone();
        run(s, TIMING, call)["holds"].clone()
    };
    for study in ["By value", "By formula"] {
        let call = call(study);
        let before = basis(&mut s, &call);
        assert!(before.is_string(), "{study}");
        run(&mut s, "parameters.change", json!({"name": "travel", "expression": "15 mm"}));
        assert_eq!(holds(&mut s, &call, &before), false, "{study}");
        run(&mut s, "parameters.change", json!({"name": "travel", "expression": "10 mm"}));
        assert_eq!(holds(&mut s, &call, &before), true, "{study}");
    }
    // The two names change places: the call has the other cube go now.
    let mut s = crossing();
    let call = json!({"movers": [slide()]});
    let before = basis(&mut s, &call);
    for (from, to) in [("Slide", "Other"), ("Guard", "Slide"), ("Other", "Guard")] {
        run(&mut s, "component.rename", json!({"component": from, "name": to}));
    }
    assert_eq!(holds(&mut s, &call, &before), false);
}

/// Adds a mesh body of the box `ends` in a component of its own, and gives its name.
fn scan(s: &mut Session, name: &str, ends: [[i32; 3]; 2]) -> String {
    let [lo, hi] = ends;
    let corner = |k: usize| [0, 1, 2].map(|axis| if (k >> axis) & 1 == 0 { lo[axis] } else { hi[axis] });
    let faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut stl = String::from("solid scan\n");
    for [a, b, c, d] in faces {
        for triangle in [[a, b, c], [a, c, d]] {
            stl.push_str("facet normal 0 0 0\nouter loop\n");
            for [x, y, z] in triangle.map(corner) {
                stl.push_str(&format!("vertex {x} {y} {z}\n"));
            }
            stl.push_str("endloop\nendfacet\n");
        }
    }
    stl.push_str("endsolid scan\n");
    let path = std::env::temp_dir().join(format!("solidcraft-motion-timing-{}-{name}.stl", std::process::id()));
    std::fs::write(&path, stl).unwrap();
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": name}));
    run(s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    run(s, "component.activate", json!({"component": 0}));
    std::fs::remove_file(&path).unwrap();
    s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap()
}

/// A mesh body is measured on its triangles: here one of the two that cross is one, and they meet as the solids
/// do. One far away changes nothing.
#[test]
fn a_mesh_that_moves_is_met_like_a_solid() {
    let mut s = crate::session();
    part(&mut s, "Base", "Plate", [40.0, 40.0, 2.0], [0.0, 0.0, -12.0]);
    part(&mut s, "Slide", "Block", [2.0; 3], [-10.0, 0.0, 1.0]);
    let mesh = scan(&mut s, "Guard", [[-1, -11, 0], [1, -9, 2]]);
    let schedules = json!([{}, {"timing": [{"mover": "guard", "after": "slide"}]}]);
    let r = run(&mut s, TIMING, json!({"movers": [slide(), guard()], "schedules": schedules}));
    let (first, second) = (&r["schedules"][0], &r["schedules"][1]);
    let clash = &first["blocked_by"];
    assert_eq!((&first["result"], &clash["b"], &clash["exact"]), (&json!("blocked"), &json!(mesh), &json!(false)), "{r}");
    assert!(near(&clash["at"], 1.6, 0.01), "{r}");
    assert!(second["result"] == "free" && near(&second["min_clearance"]["distance"], 8.0, TOLERANCE), "{r}");
}

/// An open surface counts only where a mover can come to it, and is never passed as clear there.
#[test]
fn an_open_surface_counts_only_in_the_way() {
    let calls = json!({"movers": [slide(), guard()], "schedules": [{"timing": [{"mover": "slide", "after": "guard"}]}]});
    for (x, in_the_way) in [(500, false), (5, true)] {
        let mut s = crossing();
        run(&mut s, "component.create", json!({"name": "Wall"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let line = run(&mut s, "sketch.line", json!({"points": [[x, -5], [x, 5]], "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"distance": 20, "curves": [line["curves"][0]], "body_name": "Sheet"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let r = run(&mut s, TIMING, calls.clone());
        let told = only(&r)["blocked_by"]["b"] == "Sheet"
            || only(&r)["unchecked"].as_array().is_some_and(|list| list.iter().any(|p| p["a"] == "Block" && p["b"] == "Sheet"));
        assert_eq!((only(&r)["result"] == "free", told), (!in_the_way, in_the_way), "{r}");
    }
}

/// A pair declared intended, or left out by the call, is not checked, and both commands say which it was.
#[test]
fn what_was_left_out_is_told() {
    let mut s = crossing();
    let timing = json!({"movers": [slide(), guard()]});
    let search = json!({"movers": [slide(), guard()], "delayed": "guard", "to": 0, "step": 1});
    let says = |r: &Value, what: &str| r["checked"].as_str().unwrap().contains(what);
    for (id, call) in [(TIMING, &timing), (DELAY, &search)] {
        let mut call = call.clone();
        call["exclude_pairs"] = json!([["Block", "Shield"]]);
        let r = run(&mut s, id, call);
        assert!(r["intended"].is_null() && says(&r, "exclude_pairs") && !says(&r, "`intended`"), "{r}");
    }
    assert_eq!(run(&mut s, DELAY, search.clone())["result"], "undecided");
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Block", "b": "Shield", "reason": "a brush"}));
    for (id, call) in [(TIMING, timing), (DELAY, search)] {
        let r = run(&mut s, id, call);
        let result = if id == TIMING { &only(&r)["result"] } else { &r["schedule"]["result"] };
        assert_eq!((result, r["intended"].as_array().map(Vec::len)), (&json!("free"), Some(1)), "{r}");
        assert!(r["intended"][0]["reason"] == "a brush" && says(&r, "`intended`"), "{r}");
    }
}

/// Calls with everything they may have pass where unknown parameters are errors.
#[test]
fn full_calls_pass_the_strict_contract() {
    let mut s = guard_on_a_slider(20.0);
    s.param_check = ParamCheck::Strict;
    let guard = json!({"name": "guard", "joint": "Rail", "index": 0, "values": [20], "within": [0, 20], "durations": [4]});
    let waits = json!({"mover": "slide", "after": "guard", "start": 0.5, "dwell": [1], "durations": [2]});
    let rest = json!({"sample_step": 0.5, "against": ["Shield", "Plate"], "exclude_pairs": [], "release": [], "clearance": 0.5, "gap_tolerance": 0.05, "budget_s": 30});
    let with = |more: Value| {
        let mut p = rest.clone();
        more.as_object().unwrap().iter().for_each(|(k, v)| p[k] = v.clone());
        p
    };
    let schedules = json!([{"name": "one by one", "timing": [waits]}, {"name": "parked", "timing": [{"mover": "guard", "park_at": 0}]}]);
    let r = run(&mut s, TIMING, with(json!({"movers": [slide(), guard], "schedules": schedules, "basis": null})));
    let all: Vec<&Value> = r["schedules"].as_array().unwrap().iter().map(|k| &k["result"]).collect();
    assert_eq!(all, ["free", "free"], "{r}");
    let timing = json!([{"mover": "slide", "dwell": [1], "durations": [2]}]);
    let search = json!({"movers": [slide(), guard], "delayed": "slide", "from": 4, "to": 5, "step": 1, "timing": timing});
    assert_eq!(run(&mut s, DELAY, with(search))["free"], json!([[4.0, 5.0]]));
}

/// What the call must not ask for, and why.
#[test]
fn what_cannot_be_played_is_refused() {
    let mut s = guard_on_a_slider(20.0);
    let rail = |more: Value| {
        let mut m = json!({"name": "guard", "joint": "Rail", "values": [20], "durations": [4]});
        for (k, v) in more.as_object().unwrap() {
            m[k] = v.clone();
        }
        m
    };
    let base = json!({"name": "base", "occurrences": ["Base"], "route": [{"move": [1, 0, 0]}], "durations": [1]});
    let timing = |t: Value| json!({"movers": [slide(), rail(json!({}))], "schedules": [{"timing": t}]});
    let moved = |mover: Value| json!({"movers": [slide(), mover]});
    for (p, told) in [
        (json!({"movers": []}), "1 to 8"),
        (json!({"movers": [slide(), slide()]}), "a `name` of its own"),
        (moved(base), "mover `base`"),
        (moved(json!({"name": "x"})), "give one of"),
        (moved(json!({"name": "x", "occurrences": ["Slide"]})), "`route`"),
        (moved(json!({"name": "x", "occurrences": ["Slide"], "route": [{"move": [0, 1, 0]}], "durations": [1]})), "both move the same part"),
        (moved(rail(json!({"index": 1}))), "Rail has the values 0 to 0"),
        (moved(rail(json!({"durations": [1, 2]}))), "2 numbers for 1 legs"),
        (moved(rail(json!({"durations": [0]}))), "`durations`"),
        (timing(json!([{"mover": "nobody"}])), "no mover `nobody`"),
        (timing(json!([{"mover": "slide"}, {"mover": "slide"}])), "twice"),
        (timing(json!([{"mover": "slide", "after": "guard"}, {"mover": "guard", "after": "slide"}])), "in a circle"),
        (timing(json!([{"mover": "slide", "after": "slide"}])), "in a circle"),
        (timing(json!([{"mover": "slide", "park_at": 1}])), "`park_at` is for a mover with a `joint`"),
        (timing(json!([{"mover": "slide", "park_after": 2}])), "at most 1"),
        (timing(json!([{"mover": "guard", "park_at": 1, "start": 1}])), "does not move"),
        (timing(json!([{"mover": "slide", "start": -1}])), "from 0"),
    ] {
        let r = refused(&mut s, TIMING, &p);
        assert!(r.contains(told), "{told}: {r}");
        assert!(r.starts_with("invalid parameters for `inspect.motion_timing`"), "{r}");
    }
    let movers = json!([slide(), rail(json!({}))]);
    for (p, told) in [
        (json!({"movers": movers, "delayed": "guard", "to": 1}), "`step`"),
        (json!({"movers": movers, "delayed": "guard", "from": 2, "to": 1, "step": 1}), "must not be below"),
        (json!({"movers": movers, "delayed": "guard", "to": 100, "step": 0.01}), "more than 1000"),
        (json!({"movers": movers, "delayed": "nobody", "to": 1, "step": 1}), "nobody"),
        (json!({"movers": movers, "delayed": "guard", "to": 1, "step": 1, "timing": [{"mover": "guard", "start": 1}]}), "leave out its `start`"),
    ] {
        let r = refused(&mut s, DELAY, &p);
        assert!(r.contains(told) && r.contains(DELAY), "{told}: {r}");
    }
}
