//! `joint.sweep` against stops worked out by hand: a door swinging into a block, the four-bar's
//! rocker meeting a stop and a Watt six-bar's output link meeting one, each checked against the
//! linkage solved with circle intersections and a separating-axis test of the parts' outlines.
//! `joint.find_limits` against the same stops met both ways, a slider, the four-bar's toggles
//! and the Hinge Assembly sample.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use super::{four_bar, meet, occ, part, pin, run};
use crate::Session;

/// A part made of one box (`size` from `corner`) in a new component.
fn block(s: &mut Session, name: &str, corner: [f64; 3], size: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
}

/// A 100 × 4 × 50 door hinged about Z at the origin, and a 20 × 20 block from (60, 30) in its
/// way.
fn door() -> Session {
    let mut s = Session::default();
    block(&mut s, "Door", [0.0, 0.0, 0.0], [100.0, 4.0, 50.0]);
    block(&mut s, "Block", [60.0, 30.0, 0.0], [20.0, 20.0, 50.0]);
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"}),
    );
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    s
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn hinge(s: &Session) -> f64 {
    s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").and_then(|j| j.values.first().copied()).unwrap_or(f64::NAN)
}

/// The door's face 4 mm off its hinge line meets a corner of the block at polar (r, φ) when
/// r·sin(φ − θ) = 4, so at θ = φ − asin(4 / r); the corner (80, 30) is the first.
#[test]
fn a_door_swings_until_it_meets_the_block() {
    let mut s = door();
    let corner = |x: f64, y: f64| y.det_atan2(x) - (4.0 / x.det_hypot(y)).det_asin();
    let expected =
        [(60.0, 30.0), (80.0, 30.0), (60.0, 50.0), (80.0, 50.0)].iter().map(|(x, y)| corner(*x, *y)).fold(f64::INFINITY, f64::min).to_degrees();
    let before = s.doc.clone();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "report_gaps": true}));
    assert_eq!(*s.doc, *before, "a sweep leaves the design as it was");
    assert_eq!(r["applied"], false);
    let at = num(&r["stopped_at"]);
    assert!((at - expected).abs() < 0.01 && at <= expected + 1e-9, "stopped at {at}°, the block is met at {expected}°: {r}");
    let by = &r["stopped_by"];
    let names = [by["a"].as_str(), by["b"].as_str()];
    assert!(names.contains(&Some("Door:1")) && names.contains(&Some("Block:1")), "{by}");
    let touch = Vec3::new(num(&by["at"][0]), num(&by["at"][1]), num(&by["at"][2]));
    assert!((touch.x - 80.0).abs() < 0.05 && (touch.y - 30.0).abs() < 0.05 && (0.0..=50.0).contains(&touch.z), "{touch:?}");
    assert_eq!(r["gap_method"], "brep");
    // The reported error must bound the measured gap at the starting pose.
    let accuracy = num(&r["gap_tolerance_mm"]);
    assert!((0.0..=0.0012).contains(&accuracy), "{r}");
    let samples = r["samples"].as_array().cloned().unwrap_or_default();
    assert!(samples.len() > 2, "{r}");
    let start_error = (num(&samples[0]["min_gap_mm"]) - 26.0).abs();
    assert!(start_error <= accuracy && start_error < 1e-9, "the door starts 26 mm below the block: {}", samples[0]);
    for w in samples.windows(2) {
        assert!(num(&w[1]["min_gap_mm"]) < num(&w[0]["min_gap_mm"]) && num(&w[1]["value"]) > num(&w[0]["value"]), "{w:?}");
    }
    let nearest = &r["min_gap"]["Door:1"];
    assert!(nearest["to"] == "Block:1" && num(&nearest["mm"]) < 2.0 && num(&nearest["at_value"]) < expected, "{}", r["min_gap"]);
    // Kept where it stopped on request.
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "refine": 0.001, "apply": true}));
    assert_eq!(r["applied"], true);
    assert!((hinge(&s).to_degrees() - expected).abs() < 0.002, "{}° wants {expected}°", hinge(&s).to_degrees());
    run(&mut s, "contact.create", json!({"occurrences": ["Door", "Block"]}));
    let r = run(&mut s, "contact.check", json!({}));
    assert!(r["collisions"].as_array().is_some_and(Vec::is_empty), "kept clear of the block: {r}");
}

/// Swung the other way, nothing is in the way; a limit stops it, and a sweep starting there
/// does not move.
#[test]
fn a_door_swings_free_until_its_limit() {
    let mut s = door();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": -90, "step": 5}));
    assert!(r["stopped_at"].is_null() && r["stopped_by"].is_null(), "{r}");
    assert_eq!(r["samples"].as_array().map(Vec::len), Some(19), "{r}");
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": -30, "max": 10}));
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": -90}));
    assert_eq!((r["stopped_by"].as_str(), num(&r["stopped_at"]).round()), (Some("limit"), -30.0), "{r}");
    assert!(s.execute("joint.sweep", &json!({"joint": "Hinge", "from": 20, "to": 0})).is_err(), "`from` is past the limit");
}

/// Parts already touching where the sweep starts (a door resting on its frame) do not stop it
/// while they move apart, but they do once they pass into each other: the door cannot sweep
/// through its frame.
#[test]
fn parts_touching_at_the_start_stop_it_only_passing_into_each_other() {
    let mut s = door();
    block(&mut s, "Frame", [0.0, -10.0, 0.0], [100.0, 10.0, 50.0]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90}));
    let touching = r["touching_at_start"].as_array().cloned().unwrap_or_default();
    assert_eq!(touching.len(), 1, "{r}");
    let by = &r["stopped_by"];
    assert!(by.is_object() && [&by["a"], &by["b"]].contains(&&json!("Block:1")), "the block still stops it: {r}");
    // Swung open, away from the frame: nothing stops it.
    let only = json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door"], "against": ["Frame"]});
    let r = run(&mut s, "joint.sweep", only);
    assert!(r["stopped_by"].is_null() && r["touching_at_start"].as_array().map(Vec::len) == Some(1), "{r}");
    // Swung into the frame: it stops where it starts.
    let into = json!({"joint": "Hinge", "from": 0, "to": -90, "occurrences": ["Door"], "against": ["Frame"]});
    let r = run(&mut s, "joint.sweep", into);
    let by = &r["stopped_by"];
    assert!(by.is_object() && [&by["a"], &by["b"]].contains(&&json!("Frame:1")), "{r}");
    assert!(num(&r["stopped_at"]).abs() < 0.01, "{r}");
}

fn a_slider_touching_its_wall() -> Session {
    let mut s = Session::default();
    block(&mut s, "Wall", [0.0, 0.0, 0.0], [100.0, 100.0, 100.0]);
    block(&mut s, "Slide", [100.0, 20.0, 20.0], [100.0, 100.0, 100.0]);
    let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": "Slide", "at": at, "name": "Rail"}));
    s
}

/// How near two faces of the slider's 100 mm boxes count as touching: a millionth of their
/// diagonal.
const SLIDE_TOUCH: f64 = 100.0 * 1.732_050_807_568_877_2 * 1e-6;
/// How far into the wall the slide can stop. A pose is kept clear only while the lower end of its
/// depth bracket is within the start's upper end (a touch) and the margin (a touch), and the bracket
/// is at most an eighth of the tolerance (a touch) wide; the exact intersection may count a layer that
/// thin as touching.
const SLIDE_STOP: f64 = 2.125 * SLIDE_TOUCH;

#[test]
fn a_midpoint_the_depth_bracket_leaves_open_is_decided_by_shared_volume() {
    let mut s = a_slider_touching_its_wall();
    // At the flush start the depth bracket is [0, touch]. The two boxes'
    // depth equals their x overlap. At 3 * touch it definitely grew by more
    // than touch. Between touch and twice it the bracket does not decide, and
    // the boxes' shared volume does: the stop is where they meet, within `SLIDE_STOP`.
    // A `refine` of 1e-6 is below the drive's placement noise, so the bracket of the
    // last steps is reported as `bisections`, as on main.
    let params = |refine| json!({"joint": "Rail", "from": 0, "to": -3.0 * SLIDE_TOUCH, "step": 0.001, "refine": refine});
    let coarse = run(&mut s, "joint.sweep", params(0.001));
    assert!(by_parts(&coarse["stopped_by"], "Wall:1", "Slide:1"), "{coarse}");

    let fine = run(&mut s, "joint.sweep", params(1e-6));
    assert!(by_parts(&fine["stopped_by"], "Wall:1", "Slide:1"), "{fine}");
    let at = num(&fine["stopped_at"]);
    assert!((-SLIDE_STOP..=0.0).contains(&at), "{fine}");
}

#[test]
fn find_limits_stops_a_slider_at_the_wall_it_touches() {
    let mut s = a_slider_touching_its_wall();
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Rail", "step": 10, "refine": 1e-6}));
    let (min, _, min_by, _) = limits(&r);
    assert!(by_parts(&min_by, "Wall:1", "Slide:1"), "{r}");
    assert!((-SLIDE_STOP..=0.0).contains(&min), "{r}");
}

/// A limit stops the door well short of `to`: the samples are still as fine as the motion up to
/// the limit needs, so a thin plate just inside the limit is met, not stepped over.
#[test]
fn a_thin_part_just_inside_a_limit_is_met() {
    let mut s = Session::default();
    block(&mut s, "Door", [0.0, 0.0, 0.0], [100.0, 1.0, 50.0]);
    block(&mut s, "Plate", [80.0, -32.0, 0.0], [0.5, 6.0, 50.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"}),
    );
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": -30, "max": 10}));
    // The door's face through the hinge meets the plate's far upper corner (80.5, -26).
    let expected = (-26.0f64).det_atan2(80.5).to_degrees();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": -1800}));
    let by = &r["stopped_by"];
    assert!(by.is_object() && [&by["a"], &by["b"]].contains(&&json!("Plate:1")), "the plate stops it, not the limit: {r}");
    let at = num(&r["stopped_at"]);
    assert!((at - expected).abs() < 0.01 && at >= expected - 1e-9, "stopped at {at}°, the plate is met at {expected}°: {r}");
    // The samples are as fine as the motion up to the limit needs (spread over `to`, they were
    // sixty times coarser).
    let values: Vec<f64> = r["samples"].as_array().unwrap().iter().map(|v| num(&v["value"])).collect();
    assert!(values.len() > 100, "{r}");
    for w in values.windows(2) {
        assert!((w[1] - w[0]).abs() < 0.5, "samples {}° apart: {r}", (w[1] - w[0]).abs());
    }
}

#[test]
fn a_sweep_refuses_what_it_cannot_do() {
    let mut s = door();
    for p in [
        json!({"joint": "Hinge", "to": 90}),
        json!({"joint": "Hinge", "from": 0}),
        json!({"joint": "Nope", "from": 0, "to": 90}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "index": 3}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "refine": 0}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "refine": -1}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "step": 0}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "budget_s": 0}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "budget_s": 1e6}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": [["Door"]]}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": [["Door", "Nope"]]}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": "Door"}),
        json!({"joint": "Hinge", "from": "nan", "to": 90}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door"]}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "against": ["Block"]}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "against": "*"}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": [], "against": "*"}),
        json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door"], "against": ["*", "Block"]}),
    ] {
        assert!(s.execute("joint.sweep", &p).is_err(), "{p}");
    }
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Block", "b": "Door", "name": "Lock"}));
    assert!(s.execute("joint.sweep", &json!({"joint": "Lock", "from": 0, "to": 1})).is_err(), "a rigid joint does not move");
}

/// A joint on a chain nothing grounded reaches moves nothing, whatever its value: Sweep Joint and
/// Find Limits refuse it with the reason `joint.drive` gives. They used to sweep parts that stood
/// still and find them clear all the way.
#[test]
fn a_joint_on_a_floating_chain_is_refused_not_swept_clear() {
    let mut s = door();
    block(&mut s, "Stand", [300.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "Leaf", [300.0, 0.0, 10.0], [100.0, 4.0, 50.0]);
    let at = |o: &str| json!({"occurrence": o, "point": [300, 0, 10], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Stand"), "b": at("Leaf"), "flip": true, "name": "Loose"}));
    let driven = run(&mut s, "joint.drive", json!({"joint": "Loose", "value": 30}));
    let why = driven["reason"].as_str().unwrap_or_default();
    assert!(why.starts_with("Stand:1 is not connected to anything grounded"), "{driven}");
    let sweep = json!({"joint": "Loose", "from": 0, "to": 90});
    for (command, params) in [("joint.sweep", sweep.clone()), ("joint.find_limits", json!({"joint": "Loose"}))] {
        let e = s.execute(command, &params).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(why), "{command}: {e}");
    }
    // Its stand grounded, the joint is swept.
    let stand = occ(&s, "Stand");
    run(&mut s, "occurrence.ground", json!({"occurrence": stand, "grounded": true}));
    run(&mut s, "joint.sweep", sweep);
}

/// Past its sample cap a sweep stops at the last sample it took, clear, instead of failing
/// (#5963): 4096 steps of 1e-6° from 0.
#[test]
fn a_sweep_past_its_sample_cap_stops_with_what_it_found() {
    let mut s = door();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 1e8, "step": 1e-6}));
    assert_eq!(
        (r["stopped_by"].as_str(), r["budget_ran_out"].as_str(), &r["budget_exceeded"]),
        (Some("budget"), Some("samples"), &json!(true)),
        "{r}"
    );
    assert!((num(&r["stopped_at"]) - 4096e-6).abs() < 1e-9, "{r}");
    assert_eq!(r["samples"].as_array().map(Vec::len), Some(4097), "from and each sample taken");
    // Within its caps nothing ran out.
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90}));
    assert_eq!((&r["budget_exceeded"], &r["budget_ran_out"], &r["budget_s"]), (&json!(false), &Value::Null, &Value::Null), "{r}");
}

/// A time budget that is spent before the first sample stops the sweep at `from`, with a
/// result (#5963).
#[test]
fn a_sweep_out_of_time_stops_at_the_last_value_checked_clear() {
    let mut s = door();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 10, "to": 90, "budget_s": 1e-9}));
    assert_eq!((r["stopped_by"].as_str(), r["budget_ran_out"].as_str()), (Some("budget"), Some("time")), "{r}");
    assert_eq!((num(&r["stopped_at"]), num(&r["budget_s"])), (10.0, 1e-9), "{r}");
    // A day is plenty: the block stops it as without a budget.
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "budget_s": 86400}));
    assert!(r["stopped_by"]["a"].is_string() && r["budget_ran_out"].is_null(), "{r}");
}

/// A pair left out with `exclude_pairs` is not checked: the door swings past the block to a post
/// behind it, met where the door's face meets the post's first corner (as
/// `a_door_swings_until_it_meets_the_block`). Each side of the pair met is named with its
/// component and occurrence path (#5963).
#[test]
fn an_excluded_pair_is_not_checked_and_pairs_name_their_place() {
    let mut s = door();
    block(&mut s, "Post", [20.0, 60.0, 0.0], [10.0, 10.0, 50.0]);
    let corner = |x: f64, y: f64| y.det_atan2(x) - (4.0 / x.det_hypot(y)).det_asin();
    let expected =
        [(20.0, 60.0), (30.0, 60.0), (20.0, 70.0), (30.0, 70.0)].iter().map(|(x, y)| corner(*x, *y)).fold(f64::INFINITY, f64::min).to_degrees();
    let all = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90}));
    assert!(by_parts(&all["stopped_by"], "Door:1", "Block:1"), "{all}");
    for pair in [json!(["Door", "Block"]), json!(["Block:1", "Door:1"])] {
        let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": [pair]}));
        assert_eq!(num(&r["pairs"]), num(&all["pairs"]) - 1.0, "{r}");
        let at = num(&r["stopped_at"]);
        assert!((at - expected).abs() < 0.01 && at <= expected + 1e-9, "stopped at {at}°, the post is met at {expected}°: {r}");
        let by = &r["stopped_by"];
        assert!(by_parts(by, "Door:1", "Post:1"), "{by}");
        for side in ["a", "b"] {
            let name = by[side].as_str().unwrap_or_default();
            let part = &by[format!("{side}_part")];
            assert_eq!(part["path"], json!([name]), "{by}");
            assert_eq!(part["component"].as_str(), name.split(':').next(), "{by}");
            assert_eq!(part["path_ids"].as_array().map(Vec::len), Some(1), "{by}");
        }
    }
}

/// Checking the door and block against the rest skips their mutual collision. Only the
/// root post and the other placed part are on the far side of the check (#32653).
#[test]
fn sweep_against_the_rest_checks_only_cross_pairs() {
    let mut s = door();
    block(&mut s, "Far", [200.0, 0.0, 0.0], [1.0; 3]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "corner": [20, 60, 0], "body_name": "Post"}));
    let sweep = |against: Value| json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", "Block"], "against": against});
    let listed = run(&mut s, "joint.sweep", sweep(json!(["Far", "root"])));
    assert_eq!(num(&listed["pairs"]), 4.0, "{listed}");
    for against in [json!("*"), json!(["*"])] {
        let rest = run(&mut s, "joint.sweep", sweep(against));
        assert_eq!(rest["pairs"], listed["pairs"]);
        assert_eq!(rest["stopped_by"], listed["stopped_by"]);
        assert_eq!(rest["stopped_at"], listed["stopped_at"]);
    }
    let find = |against: Value| json!({"joint": "Hinge", "occurrences": ["Door", "Block"], "against": against});
    let manual = run(&mut s, "joint.find_limits", find(json!(["Far", "root"])));
    let automatic = run(&mut s, "joint.find_limits", find(json!("*")));
    assert_eq!(limits(&manual), limits(&automatic));
}

/// Two stops in one component: excluding the first by body must still stop the door at
/// the second. Excluding the entire occurrence would miss that collision (#32653).
#[test]
fn sweep_excludes_just_the_named_bodies() {
    let mut s = door();
    let names: Vec<_> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "corner": [20, 60, 0], "body_name": "Post", "operation": "new"}));
    let sweep = |excluded: Value| json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": [excluded]});
    for pair in [json!([names[0], names[1]]), json!([names[1], "Door:1"])] {
        let r = run(&mut s, "joint.sweep", sweep(pair));
        assert!(by_parts(&r["stopped_by"], "Door:1", "Block:1"), "{r}");
        let expected = (60.0_f64.det_atan2(30.0) - (4.0 / 60.0_f64.det_hypot(30.0)).det_asin()).to_degrees();
        assert!((num(&r["stopped_at"]) - expected).abs() < 0.01, "{r}");
    }
}

/// A placed body name leaves out only that copy. The door meets the original stop
/// first, then its copy further along the swing.
#[test]
fn sweep_excludes_one_placement_of_a_body() {
    let mut s = door();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": "Block", "translate": [-40, 30, 0]}))["occurrence"].as_u64().unwrap();
    let state = s.model.state();
    let block = &state.bodies[1];
    let placed = s.doc.world_body_name(&state, &block.name, s.doc.model_body_component(block), &[copy]);
    for (name, hit) in [(&block.name, "Block:2"), (&placed, "Block:1")] {
        let args = json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door"], "against": "*", "exclude_pairs": [["Door", name]]});
        let r = run(&mut s, "joint.sweep", args);
        assert_eq!(num(&r["pairs"]), 1.0, "{r}");
        assert!(by_parts(&r["stopped_by"], "Door:1", hit), "{r}");
    }
}

/// The door, and a second body in the block's component, a stub met first: its corner (45, 8)
/// at about 5°, the block's own body at about 18°.
fn door_with_stub() -> Session {
    let mut s = door();
    run(&mut s, "component.activate", json!({"component": "Block"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 4, "height": 50, "corner": [40, 8, 0], "body_name": "Stub"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// A pair of bodies declared intended, for the session (`inspect.interference`'s `exclude_pairs`
/// with a reason) or saved in the design (`assembly.intended_contact.add`), never stops a sweep
/// or a limit search and is listed under `intended` with its reason. Only those two bodies are
/// left out: the block's other body, in the same occurrence, still stops the door (#32248).
#[test]
fn a_pair_declared_intended_does_not_stop_a_sweep() {
    let mut s = door_with_stub();
    let corner = |x: f64, y: f64| y.det_atan2(x) - (4.0 / x.det_hypot(y)).det_asin();
    let block_at =
        [(60.0, 30.0), (80.0, 30.0), (60.0, 50.0), (80.0, 50.0)].iter().map(|(x, y)| corner(*x, *y)).fold(f64::INFINITY, f64::min).to_degrees();
    let sweep = json!({"joint": "Hinge", "from": 0, "to": 90});
    // A sweep names the parts (occurrences) that meet: the stub is the block's.
    let all = run(&mut s, "joint.sweep", sweep.clone());
    assert!(by_parts(&all["stopped_by"], "Door:1", "Block:1") && num(&all["stopped_at"]) < 10.0, "the stub is met first: {all}");
    assert!(all.get("intended").is_none(), "nothing declared: {all}");
    let stopped_by_the_block = |r: &Value, reason: &str| {
        let at = num(&r["stopped_at"]);
        assert!((at - block_at).abs() < 0.01 && at <= block_at + 1e-9, "stopped at {at}°, the block is met at {block_at}°: {r}");
        assert!(by_parts(&r["stopped_by"], "Door:1", "Block:1"), "{r}");
        assert_eq!(r["intended"].as_array().map(Vec::len), Some(1), "{r}");
        let declared = &r["intended"][0];
        assert!([&declared["a"], &declared["b"]].contains(&&json!("Stub")) && declared["reason"] == reason, "{r}");
        // The two parts are still checked against each other: only the two bodies are left out.
        assert_eq!(num(&r["pairs"]), num(&all["pairs"]), "{r}");
    };
    let limits_by_the_block = |s: &mut Session, reason: &str| {
        let r = run(s, "joint.find_limits", json!({"joint": "Hinge"}));
        let (_, hi, _, hi_by) = limits(&r);
        assert!((hi - block_at).abs() < 0.01 && by_parts(&hi_by, "Door:1", "Block:1"), "max {hi}°, the block is met at {block_at}°: {r}");
        assert_eq!(r["intended"][0]["reason"], reason, "{r}");
    };

    // Declared for the session by body, as a check of the overlap would.
    run(&mut s, "inspect.interference", json!({"exclude_pairs": [["Stub", "Door:1", "a latch that springs back"]]}));
    stopped_by_the_block(&run(&mut s, "joint.sweep", sweep.clone()), "a latch that springs back");
    limits_by_the_block(&mut s, "a latch that springs back");

    // Saved in the design: another session reads it too.
    let mut saved = door_with_stub();
    run(&mut saved, "assembly.intended_contact.add", json!({"a": "Door:1", "b": "Stub", "reason": "a latch"}));
    stopped_by_the_block(&run(&mut saved, "joint.sweep", sweep.clone()), "a latch");
    limits_by_the_block(&mut saved, "a latch");
    run(&mut saved, "assembly.intended_contact.remove", json!({"a": "Door:1", "b": "Stub"}));
    let r = run(&mut saved, "joint.sweep", sweep);
    assert!(num(&r["stopped_at"]) < 10.0 && r.get("intended").is_none(), "removed, the stub stops it again: {r}");
}

/// Places a 1 mm cube 65 × 65 times, well clear of the parts under test: 4225 placements, more
/// than the 4096 a contact sweep or route check may walk.
fn place_many_pegs(s: &mut Session) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": "Peg", "grounded": true}));
    run(s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [500, 500, 0]}));
    run(s, "component.activate", json!({"component": "root"}));
    run(
        s,
        "solid.pattern.rectangular",
        json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 65, "spacing1": 2, "dir2": [0, 1, 0], "count2": 65, "spacing2": 2}),
    );
    assert!(s.doc.occurrences.len() > 4096, "{} placements", s.doc.occurrences.len());
}

/// A sweep of the parts it is given counts only those parts and the way down to them against
/// its placement budget, not every placement of the design: a design placing a part 4225
/// times elsewhere refused a sweep of two listed parts (#27045). A sweep of every part still
/// meets the budget and is refused.
#[test]
fn a_sweep_of_listed_parts_is_not_refused_for_the_designs_other_placements() {
    let mut s = door();
    place_many_pegs(&mut s);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", "Block"]}));
    assert!(by_parts(&r["stopped_by"], "Door:1", "Block:1"), "{r}");
    let e = s.execute("joint.sweep", &json!({"joint": "Hinge", "from": 0, "to": 90})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("placement budget"), "{e}");
}

/// A listed part inside a subassembly that is not listed is still checked: the sweep walks the
/// way down to it while the design's other placements stay out of its budget (#27045). The stop
/// sits where the block does, so the door meets it.
#[test]
fn a_sweep_finds_a_listed_part_inside_an_unlisted_subassembly() {
    let mut s = door();
    place_many_pegs(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "component.create", json!({"name": "Stop", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 50, "corner": [60, 30, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", "Stop"]}));
    assert!(by_parts(&r["stopped_by"], "Door:1", "Stop:1"), "{r}");
}

/// A nested part named by its path from the top, names or ids with `/` between (as replies spell
/// it), is the part that name alone gives: `occurrences`, `against` and `exclude_pairs` take it.
/// A path that is not one, from the top down, is refused with the path itself.
#[test]
fn a_sweep_takes_a_nested_part_by_its_path() {
    let mut s = door();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "component.create", json!({"name": "Stop", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 50, "corner": [60, 30, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let ids = format!("{}/{}", id_of(&s, "Frame:1"), id_of(&s, "Stop:1"));
    let by_name = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", "Stop:1"]}));
    assert!(by_parts(&by_name["stopped_by"], "Door:1", "Stop:1"), "{by_name}");
    // The path the reply gives the stop, spelt with `/`.
    let by = &by_name["stopped_by"];
    let side = if by["b"] == "Stop:1" { "b_part" } else { "a_part" };
    let spelt = by[side]["path"].as_array().map(|p| p.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("/")).unwrap_or_default();
    assert_eq!(spelt, "Frame:1/Stop:1", "{by_name}");
    for stop in [json!(spelt), json!(" Frame:1 / Stop:1 "), json!(ids)] {
        for p in [
            json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", stop]}),
            json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door"], "against": [stop]}),
        ] {
            let r = run(&mut s, "joint.sweep", p.clone());
            assert!(by_parts(&r["stopped_by"], "Door:1", "Stop:1"), "{p}: {r}");
            assert_eq!(r["stopped_at"], by_name["stopped_at"], "{p}: {r}");
        }
        let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "exclude_pairs": [["Door", "Block"], ["Door", stop]]}));
        assert!(r["stopped_by"].is_null(), "{stop}: {r}");
    }
    for wrong in ["Frame:1/Nope", "Stop:1/Frame:1", "Door:1/Stop:1", "Frame:1/Stop:1/", "/Stop:1"] {
        let p = json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", wrong]});
        let e = s.execute("joint.sweep", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(&format!("no occurrence `{wrong}`")), "{wrong}: {e}");
    }
    // Stop's one occurrence stands for its first placement: a path through a second Frame is
    // refused, not taken as the first.
    let copy = run(&mut s, "occurrence.copy", json!({"component": "Frame", "translate": [0, 0, 200]}))["occurrence"].as_u64().unwrap_or_default();
    let second = format!("{copy}/{}", id_of(&s, "Stop:1"));
    let p = json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", second]});
    let e = s.execute("joint.sweep", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("inside another copy"), "{e}");
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90, "occurrences": ["Door", "Frame:1/Stop:1"]}));
    assert!(by_parts(&r["stopped_by"], "Door:1", "Stop:1"), "{r}");
}

fn id_of(s: &Session, name: &str) -> u64 {
    s.doc.occurrences.iter().find(|o| o.name == name).map(|o| o.id).unwrap_or_else(|| panic!("no {name}"))
}

/// A contact drive past its sample budget fails, as it always has, unless the call asks it to
/// stop: then it stops at the last placement checked clear (#5963). The door turns 5000° with a
/// block well out of its reach in its contact set: far more than 4096 evenly spaced samples, but
/// the drive checks a position each 10° it turns, about 500, so the test allows it 100.
#[test]
fn a_contact_drive_stops_at_its_budget_only_when_asked() {
    use crate::cmd::motion::contact_sweep::counts;
    let mut s = Session::default();
    block(&mut s, "Door", [0.0, 0.0, 0.0], [100.0, 4.0, 50.0]);
    block(&mut s, "Far", [300.0, 0.0, 0.0], [20.0, 20.0, 50.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"}),
    );
    run(&mut s, "contact.create", json!({"occurrences": ["Door", "Far"]}));
    run(&mut s, "contact.enable_sets", json!({}));
    let before = s.doc.clone();
    counts::checks(Some(100));
    let e = s.execute("joint.drive", &json!({"joint": "Hinge", "value": 5000})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("sampling budget"), "fails by default: {e}");
    assert_eq!(*s.doc, *before);
    let r = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 5000, "stop_at_budget": true}));
    counts::checks(None);
    let b = &r["stopped_by_budget"];
    let fraction = num(&b["fraction"]);
    assert!(b["budget"] == "samples" && fraction > 0.0 && fraction < 1.0, "{r}");
    assert!((hinge(&s).to_degrees() - 5000.0 * fraction).abs() < 1e-6, "{}° at {fraction}", hinge(&s).to_degrees());
    assert_eq!(r["moved"], true, "{r}");
}

/// A 120 x 120 x 20 plate with a 40 mm bore and 48 small holes round it, and a 40 mm hub in the
/// bore, sliding on it all round, on a revolute joint about Z through `pivot`.
fn hub_in_plate(pivot: [f64; 3]) -> Session {
    let mut s = Session::default();
    block(&mut s, "Base", [-60.0, -60.0, 0.0], [120.0, 120.0, 20.0]);
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 40}));
    for (ring, radius) in [(0, 45.0f64), (1, 53.0)] {
        for k in 0..24 {
            let a = (f64::from(k) + 0.5 * f64::from(ring)) * 15f64.to_radians();
            let (sin, cos) = a.det_sin_cos();
            let at = [radius * cos, radius * sin, 20.0];
            run(&mut s, "solid.hole", json!({"position": at, "diameter": 3}));
        }
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Hub", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 20}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": pivot, "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Base"), "b": at("Hub"), "flip": true, "name": "Turn"}));
    s
}

/// A hub turning in the bore it slides on stands as it started: a whole turn is swept, the pair
/// named in `turning_in_place`, instead of the work cap running out within the first part of it on
/// measuring the two round parts at every sample. Turned about a pivot 5 mm off the bore's axis,
/// the hub goes into the plate within a few degrees and is stopped.
#[test]
fn a_hub_turning_in_its_bore_is_not_measured() {
    let mut s = hub_in_plate([0.0, 0.0, 0.0]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Turn", "from": 0, "to": 360}));
    assert!(r["stopped_by"].is_null() && r["stopped_at"].is_null(), "a whole turn: {r}");
    assert_eq!((&r["budget_exceeded"], &r["budget_ran_out"]), (&json!(false), &Value::Null), "{r}");
    let pair = |v: &Value| v.as_array().is_some_and(|p| p.contains(&json!("Hub:1")) && p.contains(&json!("Base:1")));
    let touching = r["touching_at_start"].as_array().cloned().unwrap_or_default();
    assert!(touching.len() == 1 && pair(&touching[0]), "{r}");
    let turning = r["turning_in_place"].as_array().cloned().unwrap_or_default();
    assert!(turning.len() == 1 && pair(&turning[0]), "{r}");

    let mut s = hub_in_plate([5.0, 0.0, 0.0]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Turn", "from": 0, "to": 360}));
    assert!(by_parts(&r["stopped_by"], "Hub:1", "Base:1"), "{r}");
    assert!((0.0..10.0).contains(&num(&r["stopped_at"])), "{r}");
    assert_eq!(r["turning_in_place"], json!([]), "{r}");
}

/// A ball of the socket's radius turning about its centre stands as it started whatever line it is
/// turned about, as a hub in its bore does about the bore's axis: a whole turn is swept, the pair
/// named in `turning_in_place`.
#[test]
fn a_ball_turning_in_the_socket_it_touches_is_not_measured() {
    let mut s = ball_in_a_socket(6.5);
    clearance_joint(&mut s, "Moving", "revolute", [-0.4, 0.9, -0.1]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Clearance", "from": 0, "to": 360}));
    assert!(r["stopped_by"].is_null() && r["stopped_at"].is_null(), "a whole turn: {r}");
    assert_eq!((&r["budget_exceeded"], &r["budget_ran_out"]), (&json!(false), &Value::Null), "{r}");
    for list in ["touching_at_start", "turning_in_place"] {
        let pairs = r[list].as_array().cloned().unwrap_or_default();
        assert_eq!(pairs.len(), 1, "{list}: {r}");
        assert!(pairs[0].as_array().is_some_and(|p| p.contains(&json!("Fixed:1")) && p.contains(&json!("Moving:1"))), "{list}: {r}");
    }
}

/// A half hub (the half y >= 0 of a 40 mm cylinder, 30 tall) in the 40 mm bore of a 120 x 120 x
/// 20 plate, turning about the bore's axis, with a 10 x 20 x 10 stop joined on the plate over the
/// bore's other half (x -5..5, y -30..-10). Turning about its own axis still moves what it fills:
/// the pair is measured, not named in `turning_in_place`, and the hub's flat meets the stop's
/// inner corner after atan(10 / 5) - 90° = 63.4° either way round. Left out, it would turn
/// through the stop.
#[test]
fn a_half_hub_turning_in_its_bore_is_still_measured() {
    let mut s = Session::default();
    block(&mut s, "Base", [-60.0, -60.0, 0.0], [120.0, 120.0, 20.0]);
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 40}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [-5, -30, 20], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Hub", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 20, "height": 30}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 25, "height": 32, "corner": [-25, -25, -1], "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Base"), "b": at("Hub"), "flip": true, "name": "Turn"}));

    let r = run(&mut s, "joint.sweep", json!({"joint": "Turn", "from": 0, "to": 360}));
    let pair = |v: &Value| v.as_array().is_some_and(|p| p.contains(&json!("Hub:1")) && p.contains(&json!("Base:1")));
    let touching = r["touching_at_start"].as_array().cloned().unwrap_or_default();
    assert!(touching.len() == 1 && pair(&touching[0]), "{r}");
    assert_eq!(r["turning_in_place"], json!([]), "{r}");
    assert!(by_parts(&r["stopped_by"], "Hub:1", "Base:1"), "{r}");
    assert!((60.0..68.0).contains(&num(&r["stopped_at"])), "{r}");
}

/// Where the joints have the occurrences, and their values, bit for bit.
fn pose(s: &Session) -> (Vec<(u64, [[f64; 4]; 4])>, Vec<(u64, Vec<f64>)>) {
    let placed = s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect();
    (placed, s.doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect())
}

/// The four-bar with a stop well clear of its rocker in a contact set with it, contact sets on
/// or off.
fn four_bar_with_a_far_stop(contact: bool) -> Session {
    let (mut s, _, _) = four_bar();
    stop_at(&mut s, Vec3::new(150.0, 150.0, 0.0));
    run(&mut s, "contact.create", json!({"occurrences": ["Rocker", "Stop"]}));
    run(&mut s, "contact.enable_sets", json!({"enabled": contact}));
    s
}

/// A contact drive finds the joints' frames and lays the solve out once for all the positions
/// it tries, and each position is placed as a solve of its own places it (the test build checks
/// every one); the drive ends where a drive with contact sets off does, to the last bit.
#[test]
fn a_contact_drive_lays_its_solve_out_once_for_every_position() {
    let mut s = four_bar_with_a_far_stop(true);
    let mut off = four_bar_with_a_far_stop(false);
    for v in [40.0, -25.0] {
        super::super::solve_counts::take_laid();
        let r = run(&mut s, "joint.drive", json!({"joint": "Crank", "value": v, "quiet": true}));
        assert!(r["stopped_by_contact"].is_null() && r["stopped_by_loop"].is_null(), "{r}");
        let (layouts, positions) = super::super::solve_counts::take_laid();
        assert_eq!(layouts, 1, "{v}°");
        assert!(positions > 4, "{v}°: the positions between are solved on that layout, {positions}");
        run(&mut off, "joint.drive", json!({"joint": "Crank", "value": v, "quiet": true}));
        assert_eq!(pose(&s), pose(&off), "{v}°");
    }
}

/// A drive lays its solve out on the design as it is: one whose joints changed since the last
/// drive is not solved on the layout of the one before. With the rocker pin deleted the loop is
/// open, so the crank turns without the rocker; a layout kept from before would close the loop
/// and swing it.
#[test]
fn a_contact_drive_after_its_joints_change_lays_its_solve_out_again() {
    let mut s = four_bar_with_a_far_stop(true);
    let mut off = four_bar_with_a_far_stop(false);
    for s in [&mut s, &mut off] {
        run(s, "joint.drive", json!({"joint": "Crank", "value": 20, "quiet": true}));
        run(s, "joint.delete", json!({"joint": "Rocker pin"}));
    }
    let id = occ(&s, "Rocker");
    let rocker = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform);
    let before = rocker(&s);
    super::super::solve_counts::take_laid();
    run(&mut s, "joint.drive", json!({"joint": "Crank", "value": 60, "quiet": true}));
    let (layouts, positions) = super::super::solve_counts::take_laid();
    assert_eq!(layouts, 1);
    assert!(positions > 4, "{positions}");
    assert_eq!(rocker(&s), before, "the rocker stays where the deleted pin left it");
    run(&mut off, "joint.drive", json!({"joint": "Crank", "value": 60, "quiet": true}));
    assert_eq!(pose(&s), pose(&off));
}

/// A point turned about `c` by `a` radians in the XY plane.
fn turn(p: Vec3, c: Vec3, a: f64) -> Vec3 {
    let (sin, cos) = a.det_sin_cos();
    let d = p - c;
    Vec3::new(c.x + d.x * cos - d.y * sin, c.y + d.x * sin + d.y * cos, p.z)
}

/// The XY outline of a 2 × 2 part box from `corner`, turned about `c` by `a`.
fn outline(corner: Vec3, size: f64, c: Vec3, a: f64) -> [Vec3; 4] {
    [(0.0, 0.0), (size, 0.0), (size, size), (0.0, size)].map(|(x, y)| turn(corner + Vec3::new(x, y, 0.0), c, a))
}

/// Whether two convex outlines overlap (no edge normal of either separates them).
fn overlap(a: &[Vec3; 4], b: &[Vec3; 4]) -> bool {
    for poly in [a, b] {
        for i in 0..4 {
            let e = poly[(i + 1) % 4] - poly[i];
            let n = Vec3::new(-e.y, e.x, 0.0);
            let span = |p: &[Vec3; 4]| p.iter().map(|q| q.dot(n)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
            let ((a0, a1), (b0, b1)) = (span(a), span(b));
            if a1 <= b0 || b1 <= a0 {
                return false;
            }
        }
    }
    true
}

/// The crank value (degrees, 0…`hi`) where `clear` first fails, bisected to 1e-9°.
fn first_contact(hi: f64, clear: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0.0, hi);
    assert!(clear(lo) && !clear(hi), "the stop must lie between 0° and {hi}°");
    while hi - lo > 1e-9 {
        let mid = (lo + hi) / 2.0;
        if clear(mid) { lo = mid } else { hi = mid }
    }
    lo
}

/// A part box 3 mm square about `c` (in XY), deep enough for the linkage's boxes (z −5…−3).
fn stop_at(s: &mut Session, c: Vec3) {
    block(s, "Stop", [c.x - 1.5, c.y - 1.5, -6.0], [3.0, 3.0, 4.0]);
    let id = occ(s, "Stop");
    run(s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
}

const O4: Vec3 = Vec3::new(45.0, 0.0, 0.0);

/// The four-bar's crank driven to `v`°, followed a quarter degree at a time from where it was
/// assembled: the crank pin and the rocker pin.
fn four_bar_at(v: f64, q0: Vec3) -> (Vec3, Vec3) {
    let n = ((v.abs() * 4.0).ceil() as usize).max(1);
    let (mut p, mut q) = (Vec3::new(0.0, 20.0, 0.0), q0);
    for k in 1..=n {
        let th = (90.0 + v * k as f64 / n as f64).to_radians();
        p = Vec3::new(20.0 * th.det_cos(), 20.0 * th.det_sin(), 0.0);
        let [m1, m2] = meet(p, 50.0, O4, 40.0);
        q = if m1.dist(q) <= m2.dist(q) { m1 } else { m2 };
    }
    (p, q)
}

fn angle(d: Vec3) -> f64 {
    d.y.det_atan2(d.x)
}

/// The four-bar's rocker swings into a stop: the crank stops where the rocker's box first
/// overlaps it.
#[test]
fn a_four_bar_rocker_meets_a_stop() {
    let (mut s, _, q0) = four_bar();
    let rocker = |v: f64| angle(four_bar_at(v, q0).1 - O4) - angle(q0 - O4);
    let corner = Vec3::new(q0.x, q0.y, 0.0);
    let centre = turn(corner + Vec3::new(1.0, 1.0, 0.0), O4, rocker(60.0));
    stop_at(&mut s, centre);
    let stop = [(-1.5, -1.5), (1.5, -1.5), (1.5, 1.5), (-1.5, 1.5)].map(|(x, y)| centre + Vec3::new(x, y, 0.0));
    let expected = first_contact(60.0, |v| !overlap(&outline(corner, 2.0, O4, rocker(v)), &stop));
    let r =
        run(&mut s, "joint.sweep", json!({"joint": "Crank", "from": 0, "to": 90, "refine": 0.001, "occurrences": ["Rocker"], "against": ["Stop"]}));
    let at = num(&r["stopped_at"]);
    assert!((at - expected).abs() < 0.01, "stopped at {at}°, the rocker meets the stop at {expected}°: {r}");
    let names = [r["stopped_by"]["a"].as_str(), r["stopped_by"]["b"].as_str()];
    assert!(names.contains(&Some("Rocker:1")) && names.contains(&Some("Stop:1")), "{r}");
    assert_eq!(r["pairs"], 1);
}

/// Driving the four-bar's rocker past its toggle stops where the loop can no longer close
/// (|Q| = 30: about 139.2° from the ground line).
#[test]
fn a_four_bar_sweep_stops_where_its_loop_cannot_close() {
    let (mut s, _, q0) = four_bar();
    let limit = ((900.0f64 - 3625.0) / 3600.0).det_acos().to_degrees() - q0.y.det_atan2(q0.x - 45.0).to_degrees();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Rocker", "from": 0, "to": 100, "occurrences": ["Rocker"], "against": ["Ground"]}));
    assert_eq!(r["stopped_by"].as_str(), Some("loop"), "{r}");
    let at = num(&r["stopped_at"]);
    assert!(at > limit - 1.0 && at <= limit + 1e-6, "stopped at {at}°, the loop closes up to {limit}°");
}

/// A Watt six-bar: the four-bar above, its rocker a ternary link carrying a pin R0 = Q0 + 15 x,
/// and a second loop R–S–O6 (link 40, output 35, O6 = (90, 0)). The output link's box swings
/// into a stop.
#[test]
fn a_watt_six_bar_output_meets_a_stop() {
    let (mut s, _, q0) = four_bar();
    let o6 = Vec3::new(90.0, 0.0, 0.0);
    let r0 = q0 + Vec3::new(15.0, 0.0, 0.0);
    let [s0, _] = meet(r0, 40.0, o6, 35.0);
    for (name, c) in [("Link", (r0 + s0) * 0.5), ("Output", s0)] {
        part(&mut s, name, [c.x, c.y, -5.0]);
    }
    pin(&mut s, "revolute", "Rocker arm", "Rocker", "Link", r0, Vec3::Z);
    pin(&mut s, "revolute", "Output pin", "Link", "Output", s0, Vec3::Z);
    pin(&mut s, "revolute", "Output", "Ground", "Output", o6, Vec3::Z);
    // The output's turn with the crank at `v`°, both loops followed a quarter degree at a time.
    let output = |v: f64| {
        let n = ((v.abs() * 4.0).ceil() as usize).max(1);
        let mut sp = s0;
        for k in 1..=n {
            let (_, q) = four_bar_at(v * k as f64 / n as f64, q0);
            let r = turn(r0, O4, angle(q - O4) - angle(q0 - O4));
            let [m1, m2] = meet(r, 40.0, o6, 35.0);
            sp = if m1.dist(sp) <= m2.dist(sp) { m1 } else { m2 };
        }
        angle(sp - o6) - angle(s0 - o6)
    };
    // Where the solver puts the output at 30° is where the circles say.
    let check = run(&mut s.scratch(), "joint.drive", json!({"joint": "Crank", "value": 30}));
    assert!(check["stopped_by_loop"].is_null(), "{check}");
    let corner = Vec3::new(s0.x, s0.y, 0.0);
    let centre = turn(corner + Vec3::new(1.0, 1.0, 0.0), o6, output(60.0));
    stop_at(&mut s, centre);
    let stop = [(-1.5, -1.5), (1.5, -1.5), (1.5, 1.5), (-1.5, 1.5)].map(|(x, y)| centre + Vec3::new(x, y, 0.0));
    let expected = first_contact(60.0, |v| !overlap(&outline(corner, 2.0, o6, output(v)), &stop));
    let r =
        run(&mut s, "joint.sweep", json!({"joint": "Crank", "from": 0, "to": 90, "refine": 0.001, "occurrences": ["Output"], "against": ["Stop"]}));
    let at = num(&r["stopped_at"]);
    assert!((at - expected).abs() < 0.01, "stopped at {at}°, the output meets the stop at {expected}°: {r}");
    let names = [r["stopped_by"]["a"].as_str(), r["stopped_by"]["b"].as_str()];
    assert!(names.contains(&Some("Output:1")) && names.contains(&Some("Stop:1")), "{r}");
}

/// The limits `joint.find_limits` found for the joint's first value: (min, max, min_by, max_by).
fn limits(r: &Value) -> (f64, f64, Value, Value) {
    let v = &r["values"][0];
    (num(&v["min"]), num(&v["max"]), v["min_by"].clone(), v["max_by"].clone())
}

/// A stop (or overlap) between parts `a` and `b`.
fn by_parts(by: &Value, a: &str, b: &str) -> bool {
    let names = [by["a"].as_str(), by["b"].as_str()];
    names.contains(&Some(a)) && names.contains(&Some(b))
}

/// Opened, the door meets the block as in `a_door_swings_until_it_meets_the_block`; closed the
/// other way round, the face through its hinge line reaches the block's corner (60, 50) first,
/// a turn back. Its own limits are left out of the search, and the design is not changed.
#[test]
fn find_limits_meets_the_block_both_ways_round() {
    let mut s = door();
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": -30, "max": 10}));
    let corner = |x: f64, y: f64| y.det_atan2(x) - (4.0 / x.det_hypot(y)).det_asin();
    let max = [(60.0, 30.0), (80.0, 30.0), (60.0, 50.0), (80.0, 50.0)].iter().map(|(x, y)| corner(*x, *y)).fold(f64::INFINITY, f64::min).to_degrees();
    let min = 50f64.det_atan2(60.0).to_degrees() - 360.0;
    let before = s.doc.clone();
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Hinge", "refine": 0.001}));
    assert_eq!(*s.doc, *before, "the search leaves the design as it was");
    let (lo, hi, lo_by, hi_by) = limits(&r);
    assert!((hi - max).abs() < 0.01 && hi <= max + 1e-9, "max {hi}°, the block is met at {max}°: {r}");
    assert!((lo - min).abs() < 0.01 && lo >= min - 1e-9, "min {lo}°, the block is met at {min}°: {r}");
    assert!(by_parts(&lo_by, "Door:1", "Block:1") && by_parts(&hi_by, "Door:1", "Block:1"), "{r}");
    assert_eq!((r["values"][0]["unit"].as_str(), num(&r["values"][0]["value"]), num(&r["values"][0]["range"])), (Some("deg"), 0.0, 360.0));
    assert!(r["touching_at_start"].as_array().is_some_and(Vec::is_empty) && r["overlapping_at_start"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// A door that meets nothing on a whole turn either way gets a turn, half each way from where
/// it is: alone (nothing to meet, nothing swept) and with a lamp above it.
#[test]
fn find_limits_of_a_door_that_meets_nothing_spans_a_turn() {
    let mut s = Session::default();
    block(&mut s, "Door", [0.0, 0.0, 0.0], [100.0, 4.0, 50.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": "Door", "point": [0, 0, 0]}, "flip": true, "name": "Hinge"}),
    );
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    for lamp in [false, true] {
        if lamp {
            block(&mut s, "Lamp", [0.0, 0.0, 80.0], [20.0, 20.0, 20.0]);
        }
        let r = run(&mut s, "joint.find_limits", json!({"joint": "Hinge"}));
        let (lo, hi, lo_by, hi_by) = limits(&r);
        assert!((lo + 150.0).abs() < 1e-6 && (hi - 210.0).abs() < 1e-6, "{lo}° … {hi}°");
        assert_eq!((lo_by, hi_by, num(&r["pairs"])), (json!("turn"), json!("turn"), if lamp { 1.0 } else { 0.0 }), "{r}");
    }
}

/// A slider pushed into a wall stops where they meet; the other way it meets nothing within the
/// parts' reach, and that side has no limit.
#[test]
fn find_limits_of_a_slider_leaves_a_free_side_open() {
    let mut s = Session::default();
    block(&mut s, "Slide", [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "Wall", [50.0, -20.0, -20.0], [10.0, 50.0, 50.0]);
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.create", json!({"type": "slider", "a": at("Wall"), "b": at("Slide"), "flip": true, "name": "Rail"}));
    let id = occ(&s, "Wall");
    run(&mut s, "occurrence.ground", json!({"occurrence": id, "grounded": true}));
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Rail", "refine": 0.001}));
    let v = &r["values"][0];
    // The joint's value grows one way or the other along X: the wall is met 40 mm away.
    let (closed, open) = if v["max"].is_null() { ("min", "max") } else { ("max", "min") };
    assert!((num(&v[closed]).abs() - 40.0).abs() < 0.002 && num(&v[closed]).abs() <= 40.0 + 1e-9, "{r}");
    assert!(by_parts(&v[format!("{closed}_by")], "Slide:1", "Wall:1"), "{r}");
    assert!(v[open].is_null() && v[format!("{open}_by")] == "range", "{r}");
    assert_eq!(v["unit"], "mm");
    assert!(num(&v["range"]) > 60.0, "the parts reach past the wall: {r}");
    // The slide and the wall declared intended: the wall stops neither side, and both are still
    // searched over the parts' reach (where a loop or another limit could stop them).
    run(&mut s, "inspect.interference", json!({"exclude_pairs": [["Slide", "Wall", "a buffer it may press into"]]}));
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Rail"}));
    let v = &r["values"][0];
    assert!(v["min"].is_null() && v["max"].is_null() && v["min_by"] == "range" && v["max_by"] == "range", "{r}");
    assert!(num(&v["range"]) > 60.0, "searched over the parts' reach: {r}");
    assert_eq!(r["intended"][0]["reason"], "a buffer it may press into", "{r}");
}

fn round_part(s: &mut Session, name: &str, base: [f64; 3], axis: [f64; 3], radius: f64, height: f64) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name}));
    run(s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": radius, "height": height}));
}

fn clearance_joint(s: &mut Session, moving: &str, kind: &str, axis: [f64; 3]) {
    run(s, "joint.as_built", json!({"type": kind, "a": 0, "b": moving, "at": {"occurrence": 0, "point": [0, 0, 0], "z": axis}, "name": "Clearance"}));
}

fn clearance_sweep(s: &mut Session, report_gaps: bool) -> Value {
    let r = run(s, "joint.sweep", json!({"joint": "Clearance", "from": 0, "to": 40, "step": 5, "report_gaps": report_gaps}));
    assert!(r["stopped_by"].is_null(), "{r}");
    let samples = r["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 9, "{r}");
    assert_eq!(num(&samples[8]["value"]), 40.0, "{r}");
    r
}

fn check_clearance_samples(r: &Value, distance: impl Fn(f64) -> f64) {
    let accuracy = num(&r["gap_tolerance_mm"]);
    assert!((0.0..=2e-6).contains(&accuracy), "the analytic clearance must be certified within 2 nm: {r}");
    for sample in r["samples"].as_array().unwrap() {
        let expected = distance(num(&sample["value"]));
        let measured = num(&sample["min_gap_mm"]);
        let error = (measured - expected).abs();
        assert!(error <= accuracy && error < 2e-6, "{sample}: expected {expected} mm within the reported {accuracy} mm and 2 nm");
    }
}

#[test]
fn curved_clearance_sweep_between_parallel_cylinders() {
    let mut s = Session::default();
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Fixed", [0.0, 0.0, 0.0], axis, 10.0, 70.0);
    round_part(&mut s, "Moving", [30.0, 3.0, 5.0], axis, 10.0, 20.0);
    clearance_joint(&mut s, "Moving", "slider", axis);
    check_clearance_samples(&clearance_sweep(&mut s, true), |_| 909_f64.sqrt() - 20.0);
}

#[test]
fn curved_clearance_sweep_between_perpendicular_cylinders() {
    let mut s = Session::default();
    let axis = [0.0, 1.0, 0.0];
    round_part(&mut s, "Fixed", [-30.0, 50.0, 0.0], [1.0, 0.0, 0.0], 10.0, 60.0);
    round_part(&mut s, "Moving", [0.0, 0.0, 30.0], axis, 10.0, 70.0);
    clearance_joint(&mut s, "Moving", "slider", axis);
    check_clearance_samples(&clearance_sweep(&mut s, true), |_| 10.0);
}

#[test]
fn curved_clearance_sweep_along_a_plate() {
    let mut s = Session::default();
    block(&mut s, "Plate", [-20.0, -20.0, 0.0], [20.0, 40.0, 70.0]);
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Moving", [13.0, 0.0, 5.0], axis, 10.0, 20.0);
    clearance_joint(&mut s, "Moving", "slider", axis);
    check_clearance_samples(&clearance_sweep(&mut s, true), |_| 3.0);
}

fn shaft_in_tube(bore: f64, shaft: f64) -> Session {
    let mut s = Session::default();
    let axis = [1.0, 0.0, 0.0];
    round_part(&mut s, "Tube", [0.0, 0.0, 0.0], axis, 20.0, 60.0);
    run(&mut s, "solid.cylinder", json!({"base": [-1, 0, 0], "axis": axis, "radius": bore, "height": 62, "operation": "cut"}));
    round_part(&mut s, "Shaft", [5.0, 0.0, 0.0], axis, shaft, 20.0);
    clearance_joint(&mut s, "Shaft", "slider", axis);
    s
}

#[test]
fn curved_clearance_sweep_reports_the_bolt_gap() {
    let mut s = shaft_in_tube(5.5, 5.0);
    check_clearance_samples(&clearance_sweep(&mut s, true), |_| 0.5);
}

#[test]
fn curved_clearance_sweep_moves_the_bolt_without_reporting_gaps() {
    let mut s = shaft_in_tube(5.5, 5.0);
    clearance_sweep(&mut s, false);
}

#[test]
fn curved_clearance_sweep_between_a_roller_and_an_eccentric_cam() {
    let mut s = Session::default();
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Roller", [30.0, 3.0, 0.0], axis, 10.0, 20.0);
    round_part(&mut s, "Cam", [2.0, 0.0, 0.0], axis, 10.0, 20.0);
    clearance_joint(&mut s, "Cam", "revolute", axis);
    let r = clearance_sweep(&mut s, true);
    check_clearance_samples(&r, |angle| {
        let (sin, cos) = angle.to_radians().det_sin_cos();
        (30.0 - 2.0 * cos).det_hypot(3.0 - 2.0 * sin) - 20.0
    });
}

#[test]
fn curved_clearance_sweep_moves_the_piston_without_reporting_gaps() {
    let mut s = shaft_in_tube(15.0, 14.9);
    clearance_sweep(&mut s, false);
}

#[test]
fn curved_clearance_sweep_reports_the_piston_gap() {
    let mut s = shaft_in_tube(15.0, 14.9);
    check_clearance_samples(&clearance_sweep(&mut s, true), |_| 0.1);
}

#[test]
fn curved_clearance_sweep_finds_both_piston_limits_open() {
    let mut s = shaft_in_tube(15.0, 14.9);
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Clearance"}));
    let v = &r["values"][0];
    assert!(v["min"].is_null() && v["max"].is_null() && v["min_by"] == "range" && v["max_by"] == "range", "{r}");
}

/// An O-ring (a torus of radii 10 and 2 mm) in a bore of radius 12.4 mm, sliding along it: 0.4 mm
/// apart at every value, all round the ring: the last digit of the gap would take the search too long.
fn ring_in_a_bore() -> Session {
    let mut s = Session::default();
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Fixed", [0.0, 0.0, 0.0], axis, 20.0, 25.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "axis": axis, "radius": 12.4, "height": 27, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.torus", json!({"center": [0, 0, 8], "major": 10, "minor": 2}));
    clearance_joint(&mut s, "Moving", "slider", axis);
    s
}

/// A pair whose gap the search settled for is measured to that tolerance for the rest of the sweep.
/// It went for the last digit again at every position, which made the sweep several times as long for
/// the same gaps.
#[test]
fn a_sweep_gives_up_the_solid_search_of_a_pair_once() {
    use crate::cmd::motion::contact_sweep::counts;
    let mut s = ring_in_a_bore();
    counts::take_solid_run_outs();
    let r = run(&mut s, "joint.sweep", json!({"joint": "Clearance", "from": 0, "to": 5, "step": 1, "report_gaps": true}));
    assert_eq!(counts::take_solid_run_outs(), 1, "{r}");
    assert!(r["stopped_by"].is_null() && r["gap_method"] == "brep", "{r}");
    let samples = r["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 6, "{r}");
    let error = num(&r["gap_tolerance_mm"]);
    assert!((0.0..0.2).contains(&error), "{r}");
    for sample in samples {
        // (between the two bodies' triangles it was up to 0.049 mm more)
        let off = (num(&sample["min_gap_mm"]) - 0.4).abs();
        assert!(off <= error && off < 1e-3, "{sample}: gap 0.4, reported error {error}");
    }
}

/// A limit search asks only whether the parts touch, so it never goes for the last digit of a gap. It
/// did once each way, which took longer than the rest of the search.
#[test]
fn find_limits_does_not_go_for_the_last_digit_of_a_gap() {
    use crate::cmd::motion::contact_sweep::counts;
    let mut s = ring_in_a_bore();
    counts::take_solid_run_outs();
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Clearance"}));
    assert_eq!(counts::take_solid_run_outs(), 0, "{r}");
    let v = &r["values"][0];
    assert!(v["min"].is_null() && v["max"].is_null() && v["min_by"] == "range" && v["max_by"] == "range", "{r}");
}

/// Turned about a line it is round about, a part stands in the other as it did, so each way of a
/// limit search measures their gap once, where it starts. It measured the same gap again at every
/// position, hundreds of times.
fn check_turns_in_place(s: &mut Session, axis: [f64; 3]) {
    use crate::cmd::motion::contact_sweep::counts;
    clearance_joint(s, "Moving", "revolute", axis);
    counts::take_gaps_measured();
    let r = run(s, "joint.find_limits", json!({"joint": "Clearance"}));
    assert_eq!(counts::take_gaps_measured(), 2, "{r}");
    let v = &r["values"][0];
    assert!((num(&v["min"]) + 180.0).abs() < 1e-9 && (num(&v["max"]) - 180.0).abs() < 1e-9, "{r}");
    assert!(v["min_by"] == "turn" && v["max_by"] == "turn", "{r}");
}

/// A ball of radius `ball` in the middle of a half-round socket of radius 6.5 mm.
fn ball_in_a_socket(ball: f64) -> Session {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-25.0, -25.0, -25.0], [50.0, 50.0, 25.0]);
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 6.5, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": ball}));
    s
}

#[test]
fn find_limits_measures_a_ball_turning_in_its_socket_once_each_way() {
    check_turns_in_place(&mut ball_in_a_socket(5.5), [-0.4, 0.9, -0.1]);
}

#[test]
fn find_limits_measures_a_stepped_shaft_turning_in_its_bore_once_each_way() {
    let mut s = Session::default();
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Fixed", [0.0, 0.0, 0.0], axis, 20.0, 40.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "axis": axis, "radius": 6.5, "height": 28, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 20], "axis": axis, "radius": 10.5, "height": 21, "operation": "cut"}));
    round_part(&mut s, "Moving", [0.0, 0.0, 10.0], axis, 6.0, 16.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 20.5], "axis": axis, "radius": 10, "height": 10, "operation": "join"}));
    check_turns_in_place(&mut s, axis);
}

#[test]
fn find_limits_measures_a_cone_turning_in_its_seat_once_each_way() {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-25.0, -25.0, 0.0], [50.0, 50.0, 38.0]);
    run(&mut s, "solid.cone", json!({"base": [0, 0, 40], "axis": [0, 0, -1], "radius": 19, "height": 38, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.cone", json!({"base": [0, 0, 35], "axis": [0, 0, -1], "radius": 16, "height": 32}));
    check_turns_in_place(&mut s, [0.0, 0.0, 1.0]);
}

/// A component `name` of one body made round by `makes`, then stretched about the origin along x, y and z.
fn stretched_part(s: &mut Session, name: &str, makes: &[(&str, Value)], factors: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name}));
    for (command, p) in makes {
        run(s, command, p.clone());
    }
    run(s, "solid.scale", json!({"bodies": [name], "factors": factors, "about": {"point": [0, 0, 0]}}));
}

/// An oval pin of half axes 14 and 10 mm in a hole 0.005 mm larger all round: it slides along the hole
/// as far as the search looks, 0.005 mm apart all round and all along at every position. The gap search
/// ran out of work before the first move, so the joint seemed not to move at all (#43780).
#[test]
fn find_limits_of_an_oval_pin_close_to_its_hole_are_open() {
    let mut s = Session::default();
    let block = json!({"corner": [-20, -25, 0], "length": 40, "width": 50, "height": 20, "body_name": "Fixed"});
    let hole = json!({"base": [0, 0, -1], "axis": [0, 0, 1], "radius": 10, "height": 22, "operation": "cut"});
    stretched_part(&mut s, "Fixed", &[("solid.box", block), ("solid.cylinder", hole)], [1.4005, 1.0005, 1.0]);
    let pin = json!({"base": [0, 0, 2], "axis": [0, 0, 1], "radius": 10, "height": 16, "body_name": "Moving"});
    stretched_part(&mut s, "Moving", &[("solid.cylinder", pin)], [1.4, 1.0, 1.0]);
    clearance_joint(&mut s, "Moving", "slider", [0.0, 0.0, 1.0]);
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Clearance"}));
    let v = &r["values"][0];
    assert!(v["min"].is_null() && v["max"].is_null() && v["min_by"] == "range" && v["max_by"] == "range", "{r}");
}

/// An egg of half axes 78, 60 and 48 mm in a hollow 0.12 mm larger all round, both about the middle of
/// the block's upper face: it goes down 0.12 mm until its lowest point meets the hollow's. The gap search
/// ran out of work before the first move (#43780).
#[test]
fn find_limits_stops_an_egg_at_the_bottom_of_its_hollow() {
    let mut s = Session::default();
    let block = json!({"corner": [-15, -20, -19], "length": 30, "width": 40, "height": 19, "body_name": "Fixed"});
    let ball = |more: Value| {
        let mut p = json!({"center": [0, 0, 0], "radius": 10});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ("solid.sphere", p)
    };
    stretched_part(&mut s, "Fixed", &[("solid.box", block), ball(json!({"operation": "cut"}))], [7.812, 6.012, 4.812]);
    stretched_part(&mut s, "Moving", &[ball(json!({"body_name": "Moving"}))], [7.8, 6.0, 4.8]);
    clearance_joint(&mut s, "Moving", "slider", [0.0, 0.0, 1.0]);
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Clearance"}));
    let v = &r["values"][0];
    assert!(by_parts(&v["min_by"], "Fixed:1", "Moving:1") && v["max"].is_null() && v["max_by"] == "range", "{r}");
    let error = num(&r["gap_tolerance_mm"]) + num(&r["refine_mm"]);
    assert!((num(&v["min"]) + 0.12).abs() <= error && error < 0.02, "{r}");
}

/// A ball turned about a line beside its centre does move, so it is measured on the way. Its centre
/// starts in the socket's, 0.6 mm off that line: after a turn of t the two are 1.2 sin(t / 2) mm
/// apart, and the ball meets the socket, 1 mm wider all round, where that is 1 mm.
#[test]
fn find_limits_stops_a_ball_turned_beside_its_centre() {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-25.0, -25.0, -25.0], [50.0, 50.0, 25.0]);
    run(&mut s, "solid.sphere", json!({"center": [0.6, 0, 0], "radius": 6.5, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.sphere", json!({"center": [0.6, 0, 0], "radius": 5.5}));
    clearance_joint(&mut s, "Moving", "revolute", [0.0, 0.0, 1.0]);
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Clearance", "refine": 1e-4}));
    let v = &r["values"][0];
    let error = num(&r["gap_tolerance_mm"]) + 2e-4;
    for (side, by, sign) in [("min", "min_by", -1.0), ("max", "max_by", 1.0)] {
        assert!(by_parts(&v[by], "Fixed:1", "Moving:1"), "{r}");
        let turn = sign * num(&v[side]);
        assert!(turn > 0.0 && turn < 180.0, "{r}");
        let apart = 1.2 * (0.5 * turn).to_radians().det_sin_cos().0;
        assert!((apart - 1.0).abs() <= error, "{side}: the centres are {apart} mm apart, 1 mm within {error}: {r}");
    }
}

fn check_nested_clearance(s: &mut Session, end: f64, step: f64, gap: impl Fn(f64) -> f64, lower_limit: f64) {
    clearance_joint(s, "Moving", "slider", [0.0, 0.0, 1.0]);
    let r = run(s, "joint.sweep", json!({"joint": "Clearance", "from": 0, "to": end, "step": step, "report_gaps": true}));
    assert!(r["stopped_by"].is_null() && r["budget_ran_out"].is_null(), "{r}");
    let samples = r["samples"].as_array().unwrap();
    assert_eq!(samples.len(), (end / step).round() as usize + 1, "{r}");
    let error = num(&r["gap_tolerance_mm"]);
    assert!((0.0..0.2).contains(&error), "{r}");
    for (index, sample) in samples.iter().enumerate() {
        let value = step * index as f64;
        assert!((num(&sample["value"]) - value).abs() < 1e-10, "{r}");
        let expected = gap(value);
        let measured = num(&sample["min_gap_mm"]);
        assert!((measured - expected).abs() <= error + 1e-10, "{sample}: gap {expected}, reported error {error}");
    }

    check_nested_lower_limit(s, lower_limit, if lower_limit == -1.0 { 0.16 } else { 0.03 });
}

fn check_nested_lower_limit(s: &mut Session, lower_limit: f64, tolerance: f64) -> Value {
    let r = run(s, "joint.find_limits", json!({"joint": "Clearance"}));
    let v = &r["values"][0];
    assert!(by_parts(&v["min_by"], "Fixed:1", "Moving:1"), "{r}");
    let min = num(&v["min"]);
    assert!((min - lower_limit).abs() < tolerance, "expected a stop near {lower_limit}, got {r}");
    assert!(v["max"].is_null() && v["max_by"] == "range", "{r}");
    v["min_by"]["at"].clone()
}

#[test]
fn nested_clearance_of_a_lid_in_a_box() {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-30.0, -20.0, 0.0], [60.0, 40.0, 30.0]);
    run(&mut s, "solid.box", json!({"corner": [-27, -17, 3], "length": 54, "width": 34, "height": 30, "operation": "cut"}));
    block(&mut s, "Moving", [-26.6, -16.6, 5.0], [53.2, 33.2, 10.0]);
    check_nested_clearance(&mut s, 40.0, 5.0, |t| 0.4_f64.det_hypot((t - 25.0).max(0.0)), -2.0);
}

#[test]
fn nested_clearance_of_a_cone_in_a_conical_pocket() {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-25.0, -25.0, 0.0], [50.0, 50.0, 38.0]);
    run(&mut s, "solid.cone", json!({"base": [0, 0, 40], "axis": [0, 0, -1], "radius": 19, "height": 38, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.cone", json!({"base": [0, 0, 35], "axis": [0, 0, -1], "radius": 16, "height": 32}));
    check_nested_clearance(&mut s, 1.0, 0.25, |t| (0.5 + t * 0.5) / 1.25_f64.sqrt(), -1.0);
}

fn four_pins_in_a_plate(offset: [f64; 3]) -> Session {
    let mut s = Session::default();
    let [ox, oy, oz] = offset;
    let positions = [(-12.0, -9.0), (-12.0, 9.0), (12.0, -9.0), (12.0, 9.0)];
    block(&mut s, "Fixed", [ox - 20.0, oy - 17.0, oz], [40.0, 34.0, 10.0]);
    for (x, y) in positions {
        run(&mut s, "solid.cylinder", json!({"base": [ox + x, oy + y, oz - 1.0], "radius": 2.4, "height": 12, "operation": "cut"}));
    }
    block(&mut s, "Moving", [ox - 19.0, oy - 16.0, oz + 12.0], [38.0, 32.0, 4.0]);
    for (x, y) in positions {
        run(&mut s, "solid.cylinder", json!({"base": [ox + x, oy + y, oz + 5.0], "radius": 2, "height": 8, "operation": "join"}));
    }
    s
}

#[test]
fn nested_clearance_of_four_pins_in_a_plate() {
    for offset in [[0.0; 3], [1700.0, -1800.0, 1900.0]] {
        check_nested_clearance(&mut four_pins_in_a_plate(offset), 4.0, 1.0, |_| 0.4, -2.0);
    }
}

#[test]
fn nested_clearance_limits_of_four_pins_modelled_far_from_the_origin() {
    let mut s = four_pins_in_a_plate([0.0; 3]);
    let translation = [1845.2118853263376, -1890.822571869319, -1712.343376378244];
    let axis = [-0.08098265414408819, -0.9799293994297061, -0.18215428038098527];
    let angle = -0.9569655749742121;
    for occurrence in ["Fixed", "Moving"] {
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": translation, "axis": axis, "angle": angle}));
    }
    // Both parts turn together, so the pin axes and the slider still coincide.
    let z = [0.807295354886775, 0.009483669577886308, 0.5900714109237742];
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "slider", "a": 0, "b": "Moving", "at": {"occurrence": 0, "point": translation, "z": z}, "name": "Clearance"}),
    );
    let hit = check_nested_lower_limit(&mut s, -2.0, 0.03);
    let height: f64 = (0..3).map(|i| (num(&hit[i]) - translation[i]) * z[i]).sum();
    assert!((height - 10.0).abs() < 0.02, "the shoulder reaches the fixed plate at z = 10: {hit}");
}

#[test]
fn nested_clearance_of_a_stepped_shaft_in_its_bore() {
    let mut s = Session::default();
    let axis = [0.0, 0.0, 1.0];
    round_part(&mut s, "Fixed", [0.0; 3], axis, 20.0, 40.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 10, "height": 28, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 20], "radius": 15, "height": 21, "operation": "cut"}));
    round_part(&mut s, "Moving", [0.0, 0.0, 10.0], axis, 9.5, 16.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 22], "radius": 14.5, "height": 10, "operation": "join"}));
    check_nested_clearance(&mut s, 4.0, 1.0, |_| 0.5, -2.0);
}

/// A ball of radius 10 mm in a socket of radius 10.4 mm. The ball is nearest the socket's rim, so a
/// slide by `t` leaves `sqrt(10.4² + t²) - 10`. The search for the last digit runs out of work on this
/// pair, and its triangles gave gaps up to 0.044 mm short (#43778).
#[test]
fn a_ball_in_its_socket_is_measured_on_the_solids() {
    let mut s = Session::default();
    block(&mut s, "Fixed", [-16.0, -16.0, -18.0], [32.0, 32.0, 18.0]);
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10.4, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Moving"}));
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10}));
    clearance_joint(&mut s, "Moving", "slider", [0.0, 0.0, 1.0]);
    let r = run(&mut s, "joint.sweep", json!({"joint": "Clearance", "from": 0, "to": 4, "step": 1, "report_gaps": true}));
    assert!(r["stopped_by"].is_null() && r["budget_ran_out"].is_null(), "{r}");
    assert_eq!(r["gap_method"], "brep", "{r}");
    let samples = r["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 5, "{r}");
    let allowance = num(&r["gap_tolerance_mm"]);
    for (t, sample) in samples.iter().enumerate() {
        let expected = 10.4_f64.det_hypot(t as f64) - 10.0;
        let error = (num(&sample["min_gap_mm"]) - expected).abs();
        assert!(error <= allowance && error < 1e-3, "{sample}: gap {expected}, off by {error}, allowance {allowance}");
    }
}

/// A bolt whose head rests on a block, its shank in the block's hole, on a cylindrical joint.
fn bolt_on_block(side: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": side, "width": side, "height": 10, "center": [0, 0, 5]}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "diameter": 10}));
    run(&mut s, "component.activate.parent", json!({}));
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 5, "base": [0, 0, 10]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 9.6, "height": 20, "base": [0, 0, -10], "operation": "join"}));
    run(&mut s, "component.activate.parent", json!({}));
    let joint = json!({"type": "cylindrical", "a": {"occurrence": "Base", "circle": [5, 0, 10]}, "b": {"occurrence": "Bolt", "circle": [10, 0, 10]}, "name": "J"});
    run(&mut s, "joint.create", joint);
    s
}

/// The bolt turned as a screw of `pitch` mm: how far it goes into the block before it stops (mm),
/// and what ends the other side.
fn screwed_in(side: f64, pitch: f64) -> (f64, Value) {
    let mut s = bolt_on_block(side);
    run(&mut s, "joint.screw", json!({"joint": "J", "pitch": pitch}));
    let r = run(&mut s, "joint.find_limits", json!({"joint": "J"}));
    let (lo, hi, lo_by, hi_by) = limits(&r);
    let (stop, by, other) = if lo_by.is_object() { (lo, lo_by, hi_by) } else { (hi, hi_by, lo_by) };
    assert!(by_parts(&by, "Bolt:1", "Base:1"), "{side} mm block, {pitch} mm screw: {r}");
    (stop.abs() / 360.0 * pitch, other)
}

/// A part already resting on another stops at once on the side that goes into it (#30205): the
/// bolt's curved faces made the meshes' allowance about 0.11 mm, and the head went that far into
/// the block, 41° of a 1 mm screw, before contact was reported.
#[test]
fn find_limits_of_a_bolt_resting_on_a_block_stops_at_once_going_in() {
    // Slid along its axis: down into the block it stops where it is; up it is free.
    let mut s = bolt_on_block(40.0);
    let r = run(&mut s, "joint.find_limits", json!({"joint": "J", "index": 1}));
    assert_eq!(r["touching_at_start"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["gap_method"], "brep");
    let scale = Vec3::new(40.0, 40.0, 10.0).len();
    assert!((num(&r["gap_tolerance_mm"]) - scale * 1.25e-7).abs() < 1e-12, "{r}");
    let v = &r["values"][0];
    let (down, up) = if v["min_by"].is_object() { ("min", "max") } else { ("max", "min") };
    let at = num(&v[down]);
    assert!(at.abs() <= 0.011, "stops within `refine` of where it rests, not {at} mm: {r}");
    assert!(by_parts(&v[format!("{down}_by")], "Bolt:1", "Base:1"), "{r}");
    assert_eq!(v[format!("{up}_by")], "range", "{r}");
    // As a 1 mm screw, turned down into the block: it stops within `refine` of where it rests
    // (it went 0.115 mm, 41°), and turns freely the other way.
    let (into, other) = screwed_in(40.0, 1.0);
    assert!(into <= 0.011, "a 1 mm screw goes {into} mm into the block");
    assert_eq!(other, "turn");
    // On a wider block the allowance spans more samples than the sweep keeps: still at once.
    let (into, _) = screwed_in(70.0, 1.0);
    assert!(into <= 0.011, "on a 70 mm block it goes {into} mm in");
    // A screw so fine that a whole turn goes in less than the allowance: the meshes find no
    // stop, the exact volume where the turn ends does.
    let (into, _) = screwed_in(40.0, 0.1);
    assert!(into <= 0.011, "a 0.1 mm screw goes {into} mm in");
}

/// A 20 × 20 × 10 slider with an 8 mm bore (a curved face, so its meshes have an allowance of
/// twice their 0.03 mm chord) resting on a base, on a slider joint along X, with a bump (a body of
/// the base) 0.06 mm from each of its ends. With `cap`, a part fixed to the slider: a 3 mm cube
/// standing on it, touching it, and 25 bars 0.4 mm square down its bore, clear of its wall.
fn slider_between_bumps(cap: bool) -> Session {
    let mut s = Session::default();
    block(&mut s, "Base", [-40.0, -20.0, 0.0], [100.0, 40.0, 10.0]);
    for corner in [[-10.0, -20.0, 10.0], [20.06, -20.0, 10.0]] {
        run(&mut s, "solid.box", json!({"length": 9.94, "width": 40, "height": 10, "corner": corner}));
    }
    block(&mut s, "Slider", [0.0, -10.0, 10.0], [20.0, 20.0, 10.0]);
    run(&mut s, "solid.hole", json!({"position": [10, 0, 20], "diameter": 8}));
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.create", json!({"type": "slider", "a": at("Base"), "b": at("Slider"), "flip": true, "name": "Rail"}));
    if cap {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Cap", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [2, -8, 20]}));
        for i in -2..=2 {
            for j in -2..=2 {
                let corner = [9.8 + 0.8 * f64::from(i), -0.2 + 0.8 * f64::from(j), 12.0];
                run(&mut s, "solid.box", json!({"length": 0.4, "width": 0.4, "height": 10, "corner": corner}));
            }
        }
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Slider", "b": "Cap", "name": "Fixed"}));
    }
    s
}

/// The slider swept into a bump: whichever way the joint's value grows along X, one is met
/// 0.06 mm away.
fn swept_into_a_bump(s: &mut Session, step: f64, exclude: Value) -> Value {
    run(s, "joint.sweep", json!({"joint": "Rail", "from": 0, "to": 0.2, "step": step, "exclude_pairs": exclude}))
}

/// Samples 0.003 mm apart: every clear one is kept (about 40), so the exact search stops the
/// slider within `refine` of the bump, well short of the meshes' allowance. It goes in once the
/// shared volume passes 1e-6 × 30³ = 0.027 mm³, across the slider's 20 × 10 mm end: 0.000135 mm
/// past the bump, at 0.060135 mm. Parts fixed to each other and touching at the start (the cap on
/// the slider) cost that search no intersection: their relative placement never changes.
/// Searched, each of the cap's bodies with a box overlapping the slider's (the 25 bars at least)
/// would take one where the sweep starts and one where it stops: 50, past the sweep's 48, and the
/// stop would say `intersections`. The stop is the one the sweep finds with that pair left out.
#[test]
fn a_sweep_spends_no_intersection_on_parts_fixed_to_each_other() {
    let mut s = slider_between_bumps(true);
    let r = swept_into_a_bump(&mut s, 0.003, json!([]));
    assert_eq!(r["touching_at_start"].as_array().map(Vec::len), Some(2), "the cap and the slider touch too: {r}");
    assert!(by_parts(&r["stopped_by"], "Slider:1", "Base:1") && r["budget_ran_out"].is_null(), "{r}");
    let at = num(&r["stopped_at"]);
    assert!((0.05..=0.0602).contains(&at), "stops within `refine` of the bump 0.06 mm away, not at {at} mm: {r}");
    let alone = swept_into_a_bump(&mut s, 0.003, json!([["Slider", "Cap"]]));
    assert_eq!(alone["touching_at_start"].as_array().map(Vec::len), Some(1), "{alone}");
    assert!((num(&alone["stopped_at"]) - at).abs() < 1e-12 && alone["budget_ran_out"].is_null(), "the same stop as with the cap: {alone}");
}

/// Samples 0.0011 mm apart, the step where the slider goes into the bump (at 0.060135 mm, about
/// the 55th). Its meshes' allowance (0.06) kept main going to about 0.12 mm, past the 32 earliest
/// and latest samples the exact onset search keeps, and left that onset unknown (`samples`). The
/// depth bracket of the slider and the bump does not decide there, so their exact shared volume
/// does, at the step it goes in: the onset is among the kept samples, and the stop is the last
/// clear pose before the bump with no budget run out.
#[test]
fn a_sweep_stops_a_pair_touching_at_the_start_at_the_bump_it_meets() {
    let mut s = slider_between_bumps(false);
    let r = swept_into_a_bump(&mut s, 0.0011, json!([]));
    assert_eq!(r["touching_at_start"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(by_parts(&r["stopped_by"], "Slider:1", "Base:1"), "the proved contact: {r}");
    assert_eq!((&r["budget_ran_out"], &r["budget_exceeded"]), (&Value::Null, &json!(false)), "{r}");
    let stop = num(&r["stopped_at"]);
    assert!((0.0589..=0.06).contains(&stop), "the last checked pose before the bump: {r}");
}

/// The four-bar's rocker swings between its toggles, where the loop can no longer close (|Q| =
/// 70 and |Q| = 30, about 69.3° and 139.2° from the ground line): both sides stop there.
#[test]
fn find_limits_of_a_four_bar_rocker_stops_at_its_toggles() {
    let (mut s, _, q0) = four_bar();
    let start = q0.y.det_atan2(q0.x - 45.0).to_degrees();
    // |Q|² = 45² + 40² + 2·45·40·cos φ.
    let toggle = |q: f64| ((q * q - 3625.0) / 3600.0).det_acos().to_degrees() - start;
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Rocker", "occurrences": ["Rocker"], "against": ["Ground"]}));
    let (lo, hi, lo_by, hi_by) = limits(&r);
    assert_eq!((lo_by, hi_by), (json!("loop"), json!("loop")), "{r}");
    assert!(hi > toggle(30.0) - 1.0 && hi <= toggle(30.0) + 1e-6, "max {hi}°, the loop closes up to {}°", toggle(30.0));
    assert!(lo < toggle(70.0) + 1.0 && lo >= toggle(70.0) - 1e-6, "min {lo}°, the loop closes down to {}°", toggle(70.0));
}

/// The Hinge Assembly sample (#5968): its leaves sit end to end along the pin, mated face to face
/// at the pin's end, so they touch across that end and meet nothing else on a whole turn either
/// way. A whole turn each way is what `joint.sweep` ran out of work on (from 60° to 360°); the
/// search has the room for it.
#[test]
fn find_limits_of_the_hinge_sample_spans_a_turn() {
    let sample = crate::sample::samples().into_iter().find(|x| x.name == "Hinge Assembly").expect("the hinge sample");
    let mut s = Session::default();
    s.run_script(&(sample.script)()).unwrap_or_else(|e| panic!("{e}"));
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Hinge"}));
    let (lo, hi, lo_by, hi_by) = limits(&r);
    assert!((lo + 120.0).abs() < 1e-6 && (hi - 240.0).abs() < 1e-6, "{lo}° … {hi}°: {r}");
    assert_eq!((lo_by, hi_by), (json!("turn"), json!("turn")), "{r}");
    let touching = r["touching_at_start"].as_array().cloned().unwrap_or_default();
    assert!(touching.len() == 1 && touching[0].as_array().is_some_and(|p| p.contains(&json!("Leaf A:1")) && p.contains(&json!("Leaf B:1"))), "{r}");
    assert!(r["overlapping_at_start"].as_array().is_some_and(Vec::is_empty), "{r}");
    // The same whole turn fits `joint.sweep`'s own work now (pairs whose boxes only touch cost
    // nothing), where it ran out going from 60° to 0° two degrees at a time.
    let r = run(&mut s, "joint.sweep", json!({"joint": "Hinge", "from": 60, "to": 0, "step": 2}));
    assert!(r["stopped_by"].is_null(), "{r}");
}

/// Two parts of two bodies each: a post with a pin of radius 5 on Z and a stop block at
/// (40…50, 10…20), and an arm turning about Z with a pin of radius 3 inside the post's (the pins
/// are in each other where it starts, as deep wherever the arm turns) and a 4 mm plate from x 10
/// to 60. The plate's faces, 2 mm off the axis, meet the block's corners as the door's do: the
/// pins in each other must not hide that.
#[test]
fn find_limits_sees_arms_meet_behind_pins_already_in_each_other() {
    let mut s = Session::default();
    for (name, corner, size, radius) in [("Post", [40.0, 10.0, 0.0], [10.0, 10.0, 20.0], 5), ("Arm", [10.0, -2.0, 0.0], [50.0, 4.0, 20.0], 3)] {
        block(&mut s, name, corner, size);
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": radius, "height": 20, "operation": "new"}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let post = occ(&s, "Post");
    run(&mut s, "occurrence.ground", json!({"occurrence": post, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at("Post"), "b": at("Arm"), "flip": true, "name": "Swing"}));
    let corners = [(40.0f64, 10.0f64), (50.0, 10.0), (40.0, 20.0), (50.0, 20.0)];
    let max = corners.iter().map(|(x, y)| y.det_atan2(*x) - (2.0 / x.det_hypot(*y)).det_asin()).fold(f64::INFINITY, f64::min).to_degrees();
    let min =
        corners.iter().map(|(x, y)| y.det_atan2(*x) + (2.0 / x.det_hypot(*y)).det_asin()).fold(f64::NEG_INFINITY, f64::max).to_degrees() - 360.0;
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Swing", "refine": 0.001}));
    let (lo, hi, lo_by, hi_by) = limits(&r);
    // The joint's value may grow either way round Z.
    let near = |a: f64, b: f64| (a - b).abs() < 0.05;
    assert!((near(hi, max) && near(lo, min)) || (near(hi, -min) && near(lo, -max)), "{lo}° … {hi}°, the block is met at {max}° and {min}°: {r}");
    assert!(by_parts(&lo_by, "Arm:1", "Post:1") && by_parts(&hi_by, "Arm:1", "Post:1"), "{r}");
    let overlapping = r["overlapping_at_start"].as_array().cloned().unwrap_or_default();
    assert!(overlapping.len() == 1 && by_parts(&overlapping[0], "Arm:1", "Post:1") && num(&overlapping[0]["depth_mm"]) > 1.0, "{r}");
}

#[test]
fn find_limits_refuses_what_it_cannot_do() {
    let mut s = door();
    for p in [
        json!({}),
        json!({"joint": "Nope"}),
        json!({"joint": 5.5}),
        json!({"joint": "Hinge", "index": 1}),
        json!({"joint": "Hinge", "index": -1}),
        json!({"joint": "Hinge", "refine": 0}),
        json!({"joint": "Hinge", "refine": 1e9}),
        json!({"joint": "Hinge", "refine": "nan"}),
        json!({"joint": "Hinge", "step": 0}),
        json!({"joint": "Hinge", "step": -1}),
        json!({"joint": "Hinge", "occurrences": ["Door"]}),
        json!({"joint": "Hinge", "against": ["Block"]}),
        json!({"joint": "Hinge", "occurrences": ["Door"], "against": ["Door"]}),
        json!({"joint": "Hinge", "occurrences": ["Door", "Block"], "contact_sets": true}),
    ] {
        assert!(s.execute("joint.find_limits", &p).is_err(), "{p}");
    }
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Block", "b": "Door", "name": "Lock"}));
    assert!(s.execute("joint.find_limits", &json!({"joint": "Lock"})).is_err(), "a rigid joint does not move");
}

#[test]
fn joint_sweep_apply_preserves_expr_baselines_prunes_pending_moves_and_restores() {
    let mut s = Session::default();
    block(&mut s, "A", [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "B", [20.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    let b_occ = occ(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "ang0", "expression": "0 deg"}));
    run(&mut s, "parameters.add", json!({"name": "dist0", "expression": "5 mm"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "cylindrical", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": ["ang0", "dist0"], "name": "Cyl"}),
    );
    // Queue an uncaptured move on B that will be superseded by sweeping Cyl.
    run(&mut s, "occurrence.move", json!({"occurrence": b_occ, "translate": [0, 0, 10], "capture": false}));
    assert!(s.pending_moves.contains_key(&b_occ));

    let r = run(&mut s, "joint.sweep", json!({"joint": "Cyl", "index": 0, "from": 0, "to": 60, "apply": true}));
    assert_eq!(r["applied"], true, "{r}");
    assert!((s.doc.assembly.joints[0].values[0] - 60.0_f64.to_radians()).abs() < 1e-6);
    assert!((s.doc.assembly.joints[0].values[1] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));
    assert!(!s.pending_moves.contains_key(&b_occ));

    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![0.0, 5.0]));
    assert_eq!(s.doc.assembly.joints[0].base_exprs, vec![Some("ang0".to_string()), Some("dist0".to_string())]);

    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": true}));
    assert!(s.doc.assembly.joints[0].values[0].abs() < 1e-9);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("ang0"));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));

    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": false}));
    assert!((s.doc.assembly.joints[0].values[0] - 60.0_f64.to_radians()).abs() < 1e-6);
    let idx = s.doc.feature_index(cp_id).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": idx}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("ang0"));
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": cp_id}));
    assert_eq!(s.doc.assembly.joints[0].base_values, None);
    assert!(s.doc.assembly.joints[0].values[0].abs() < 1e-9);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("ang0"));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));
}

#[test]
fn joint_sweep_same_value_after_cp1_creates_cp2_and_prevents_expr_resurrection() {
    let mut s = Session::default();
    block(&mut s, "A", [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "B", [20.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": ["gap"], "name": "Rail"}));
    let _cp1 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();

    // Sweeping from 5 to 5 with apply: true clears "gap" at the same numeric value.
    let r = run(&mut s, "joint.sweep", json!({"joint": "Rail", "from": 5, "to": 5, "apply": true}));
    assert_eq!(r["applied"], true, "{r}");
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);

    let cp2 = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "20 mm"}));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);

    run(&mut s, "timeline.suppress", json!({"feature": cp2, "suppressed": true}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
    assert!((s.doc.assembly.joints[0].values[0] - 20.0).abs() < 1e-6);
}

/// A value a motion link sets cannot be driven: a sweep of it reported clear all the way, and a
/// limit search a full turn, with nothing moving.
#[test]
fn a_value_that_follows_a_motion_link_is_not_swept() {
    let mut s = door();
    block(&mut s, "Wheel", [-40.0, -40.0, 0.0], [10.0, 10.0, 10.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": 0, "point": [-35, -35, 0]}, "b": {"occurrence": "Wheel", "point": [-35, -35, 0]}, "flip": true, "name": "Turn"}),
    );
    run(&mut s, "joint.motion_link", json!({"a": "Turn", "b": "Hinge", "ratio": 2}));
    for (cmd, params) in [("joint.sweep", json!({"joint": "Hinge", "from": 0, "to": 90})), ("joint.find_limits", json!({"joint": "Hinge"}))] {
        let e = s.execute(cmd, &params).expect_err(cmd).to_string();
        assert!(e.contains("Hinge's angle follows Turn's angle through a motion link"), "{e}");
    }
    let r = run(&mut s, "joint.find_limits", json!({"joint": "Turn"}));
    assert_eq!(r["values"].as_array().map(Vec::len), Some(1), "{r}");
}

/// #33065: Base (grounded) has a 400 × 60 × 10 rail with its top at z = 0 and a 10 × 60 × 40 stop
/// block at x = 60; Carriage has a 60 × 60 × 5 plate at z = 20 and a 6 × 6 grid of 36 Ø4 × 20
/// pins resting on the rail. Without `budget_s`, the exact check hits its 48-intersection cap on
/// the pins resting on the rail and names the unchecked pairs with `why: "cap"`; with `budget_s`,
/// the cap is lifted, the sweep checks every pair, stops where the plate meets the stop at 30 mm,
/// and leaves `budget_exceeded: false` and `unchecked_pairs` absent.
#[test]
fn budget_s_lifts_the_exact_intersection_cap_and_reports_unchecked_pairs() {
    let mut s = Session::default();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 400, "width": 60, "height": 10, "corner": [-200, -30, -10], "operation": "new", "body_name": "Rail"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 60, "height": 40, "corner": [60, -30, 0], "operation": "new", "body_name": "Stop"}));

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Carriage", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [-30, -30, 20], "operation": "new", "body_name": "Plate"}));
    for i in 0..6 {
        for j in 0..6 {
            let x = -25.0 + 10.0 * f64::from(i);
            let y = -25.0 + 10.0 * f64::from(j);
            run(
                &mut s,
                "solid.cylinder",
                json!({"diameter": 4, "height": 20, "base": [x, y, 0], "operation": "new", "body_name": format!("Pin_{i}_{j}")}),
            );
        }
    }

    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [1, 0, 0]});
    run(&mut s, "joint.create", json!({"type": "slider", "a": at("Base"), "b": at("Carriage"), "flip": true, "name": "X"}));

    // Without `budget_s`: 36 curved pins on the rail need 72 exact intersections, exceeding the
    // default cap of 48. The sweep reports `budget_ran_out: "intersections"` and names the
    // unchecked pin/rail pairs with `why: "cap"`.
    let capped =
        run(&mut s, "joint.sweep", json!({"joint": "X", "from": 0, "to": 50, "step": 2, "occurrences": ["Carriage:1"], "against": ["Base:1"]}));
    let capped_at = num(&capped["stopped_at"]);
    assert!((capped_at - 30.0).abs() < 0.05, "expected plate to meet stop at ~30 mm, got {capped_at}: {capped}");
    assert!(by_parts(&capped["stopped_by"], "Carriage:1", "Base:1"), "{capped}");
    assert_eq!((&capped["budget_exceeded"], capped["budget_ran_out"].as_str()), (&json!(true), Some("intersections")), "{capped}");
    let unchecked = capped["unchecked_pairs"].as_array().expect("unchecked_pairs must be populated when cap runs out");
    assert_eq!(unchecked.len(), 12, "36 pins - 24 checked within 48 booleans = 12 unchecked: {capped}");
    for entry in unchecked {
        let parts = [entry["a"].as_str(), entry["b"].as_str()];
        assert!(parts.contains(&Some("Carriage:1")) && parts.contains(&Some("Base:1")), "{entry}");
        let bodies = entry["bodies"].as_array().expect("bodies array");
        assert_eq!(bodies.len(), 2, "{entry}");
        let (a_body, b_body) = (bodies[0].as_str().unwrap_or_default(), bodies[1].as_str().unwrap_or_default());
        if entry["a"] == "Base:1" {
            assert!(a_body == "Rail" && b_body.starts_with("Pin_"), "{entry}");
        } else {
            assert!(a_body.starts_with("Pin_") && b_body == "Rail", "{entry}");
        }
        assert_eq!(entry["why"].as_str(), Some("cap"), "{entry}");
    }

    // With `budget_s`: the exact-intersection cap is lifted, so all 36 pins are checked within
    // the deadline and `unchecked_pairs` is omitted.
    let timed = run(
        &mut s,
        "joint.sweep",
        json!({"joint": "X", "from": 0, "to": 50, "step": 2, "occurrences": ["Carriage:1"], "against": ["Base:1"], "budget_s": 60}),
    );
    let timed_at = num(&timed["stopped_at"]);
    assert!((timed_at - 30.0).abs() < 0.05, "expected plate to meet stop at ~30 mm, got {timed_at}: {timed}");
    assert!(by_parts(&timed["stopped_by"], "Carriage:1", "Base:1"), "{timed}");
    assert_eq!((&timed["budget_s"], &timed["budget_exceeded"], &timed["budget_ran_out"]), (&json!(60.0), &json!(false), &Value::Null), "{timed}");
    assert!(timed.get("unchecked_pairs").is_none(), "unchecked_pairs must be omitted when empty: {timed}");
}

/// Two joints linked in a motion link whose chains are joined to nothing grounded: `cannot_move`
/// returns `None` for linked joints, so `joint.sweep` and `joint.find_limits` probe movement and
/// refuse instead of reporting clear all the way round.
#[test]
fn a_linked_joint_that_moves_nothing_is_refused_by_sweep_and_find_limits() {
    let mut s = door();
    block(&mut s, "C", [40.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "D", [60.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "E", [80.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    block(&mut s, "F", [100.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = |o: u64, x: f64| json!({"occurrence": o, "point": [x, 5, 0], "z": [0, 0, 1]});
    let (c, d, e, f) = (occ(&s, "C"), occ(&s, "D"), occ(&s, "E"), occ(&s, "F"));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(c, 55.0), "b": at(d, 55.0), "name": "Loose"}));
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(e, 95.0), "b": at(f, 95.0), "name": "Follower"}));
    run(&mut s, "joint.motion_link", json!({"a": "Loose", "b": "Follower", "ratio": 1}));
    for (cmd, params) in
        [("joint.sweep", json!({"joint": "Loose", "from": 0, "to": 30, "step": 15})), ("joint.find_limits", json!({"joint": "Loose"}))]
    {
        let err = s.execute(cmd, &params).expect_err(cmd).to_string();
        assert!(err.contains("moves nothing"), "{cmd}: {err}");
    }
}
