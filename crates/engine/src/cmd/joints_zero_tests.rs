//! `joint.set_zero`: a joint's value gets another number where it stands and no part moves (#44893).
//! Most tests build an assembly twice, give one of them another zero, and move both the same way:
//! every part must be in the same place in both.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use super::tests::{four_bar, occ, part, pin, place, run};
use crate::Session;

/// The value `index` of `joint` as `joint.list` gives it (degrees or mm), with its limits.
fn listed(s: &mut Session, joint: &str, index: usize) -> (f64, Value) {
    let l = run(s, "joint.list", json!({"quiet": true}));
    let j = l["joints"].as_array().into_iter().flatten().find(|j| j["name"] == joint).cloned().unwrap_or_default();
    (j["values"][index]["value"].as_f64().unwrap_or(f64::NAN), j["values"][index]["limits"].clone())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-7
}

/// Every part is in the same place in both.
#[track_caller]
fn same_places(a: &Session, b: &Session, when: &str) {
    let (a, b) = (crate::cmd::motion::positions(a), crate::cmd::motion::positions(b));
    assert_eq!(a.iter().count(), b.iter().count(), "{when}");
    for ((name, x), (_, y)) in a.iter().zip(b.iter()) {
        let most = x.iter().flatten().zip(y.iter().flatten()).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max);
        assert!(most < 1e-6, "{when}: {name} is {most} apart\n{x:?}\n{y:?}");
    }
}

#[track_caller]
fn refused(s: &mut Session, p: Value) -> String {
    let (doc, steps) = (s.doc.clone(), s.undo.len());
    let e = match s.execute("joint.set_zero", &p) {
        Ok(r) => panic!("{p} was not refused: {r}"),
        Err(e) => e.to_string(),
    };
    assert_eq!(s.doc, doc, "{e}");
    assert_eq!(s.undo.len(), steps, "{e}");
    e
}

/// A grounded base and an arm on joint `J` of `kind`, away from the origin and at a slant.
fn arm(kind: &str, flip: bool) -> Session {
    arm_at(kind, flip, &[], None)
}

/// [`arm`] with `parameters` (name, expression), and the joint made at `values`, which may follow
/// them: a joint keeps a value's expression from when it is made, and `joint.drive` works one out
/// once.
fn arm_at(kind: &str, flip: bool, parameters: &[(&str, String)], values: Option<Value>) -> Session {
    let mut s = Session::default();
    for (name, expression) in parameters {
        run(&mut s, "parameters.add", json!({"name": name, "expression": expression}));
    }
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    part(&mut s, "Arm", [7.0, 3.0, 5.0]);
    let g = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    let at = |o: &str, p: [f64; 3]| json!({"occurrence": o, "point": p, "z": [0.6, 0, 0.8], "x": [0, 1, 0]});
    let (a, b) = (at("Base", [1.0, 2.0, 3.0]), at("Arm", [7.0, 3.0, 5.0]));
    let mut p = json!({"type": kind, "name": "J", "a": a, "b": b, "flip": flip, "offset": 4, "angle": 25});
    if let Some(values) = values {
        p["values"] = values;
    }
    run(&mut s, "joint.create", p);
    s
}

/// Every value of every joint type that has a zero to set, at a pose with all of them off zero and
/// between limits: the arm stays, the number and the limits shift, and each end of the reach is
/// where it was.
#[test]
fn each_type_keeps_its_part_and_its_reach() {
    for (kind, angles) in [
        ("revolute", vec![true]),
        ("slider", vec![false]),
        ("cylindrical", vec![true, false]),
        ("pin_slot", vec![true, false]),
        ("planar", vec![false, false, true]),
    ] {
        for flip in [false, true] {
            for index in 0..angles.len() {
                let mut plain = arm(kind, flip);
                for i in 0..angles.len() {
                    run(&mut plain, "joint.limits", json!({"joint": "J", "index": i, "min": -10, "max": 170}));
                }
                let pose: Vec<f64> = (0..angles.len()).map(|i| 30.0 + 11.0 * i as f64).collect();
                run(&mut plain, "joint.drive", json!({"joint": "J", "values": pose.clone()}));
                let mut zeroed = plain.scratch();
                let what = format!("{kind} flip {flip} value {index}");
                let r = run(&mut zeroed, "joint.set_zero", json!({"joint": "J", "value": index, "to": 5}));
                let (was, by) = (pose[index], pose[index] - 5.0);
                assert!(
                    near(r["was"].as_f64().unwrap(), was) && near(r["now"].as_f64().unwrap(), 5.0) && near(r["shift"].as_f64().unwrap(), by),
                    "{what}: {r}"
                );
                assert_eq!(r["unit"], if angles[index] { "deg" } else { "mm" }, "{what}");
                same_places(&plain, &zeroed, &what);
                let (now, limits) = listed(&mut zeroed, "J", index);
                assert!(near(now, 5.0), "{what}: {now}");
                assert!(near(limits[0].as_f64().unwrap(), -10.0 - by) && near(limits[1].as_f64().unwrap(), 170.0 - by), "{what}: {limits}");
                // Past both ends: the limits stop the arm where they did.
                for asked in [-500.0, 500.0, 60.0] {
                    let mut there = pose.clone();
                    there[index] = asked;
                    run(&mut plain, "joint.drive", json!({"joint": "J", "values": there.clone()}));
                    there[index] = asked - by;
                    run(&mut zeroed, "joint.drive", json!({"joint": "J", "values": there}));
                    same_places(&plain, &zeroed, &format!("{what} driven to {asked}"));
                }
            }
        }
    }
}

/// A hinge that turns the other way (`reverse`, #33564) keeps its part and its reach too, with its
/// angle a number or an expression.
#[test]
fn a_reversed_hinge_keeps_its_part_and_its_reach() {
    for typed in [false, true] {
        for flip in [false, true] {
            let mut plain = arm_at("revolute", flip, &[("lean", "25 deg".to_string())], None);
            run(&mut plain, "joint.edit", json!({"joint": "J", "reverse": true}));
            if typed {
                run(&mut plain, "joint.edit", json!({"joint": "J", "angle": "lean"}));
            }
            run(&mut plain, "joint.limits", json!({"joint": "J", "min": -10, "max": 170}));
            run(&mut plain, "joint.drive", json!({"joint": "J", "value": 30}));
            let mut zeroed = plain.scratch();
            let what = format!("flip {flip}, typed {typed}");
            run(&mut zeroed, "joint.set_zero", json!({"joint": "J", "to": 5}));
            assert!(near(listed(&mut zeroed, "J", 0).0, 5.0), "{what}");
            same_places(&plain, &zeroed, &what);
            for asked in [-500.0, 500.0, 60.0] {
                run(&mut plain, "joint.drive", json!({"joint": "J", "value": asked}));
                run(&mut zeroed, "joint.drive", json!({"joint": "J", "value": asked - 25.0}));
                same_places(&plain, &zeroed, &format!("{what} driven to {asked}"));
            }
            if typed {
                for s in [&mut plain, &mut zeroed] {
                    run(s, "parameters.change", json!({"changes": {"lean": "-40 deg"}}));
                }
                same_places(&plain, &zeroed, &format!("{what}, its angle changed"));
            }
        }
    }
}

/// One undo step takes all of it back, and the design keeps the new zero when saved and opened.
#[test]
fn one_undo_step_and_saved_with_the_design() {
    let mut s = arm("slider", true);
    run(&mut s, "joint.limits", json!({"joint": "J", "min": 0, "max": 150}));
    run(&mut s, "joint.drive", json!({"joint": "J", "value": 30}));
    let (before, steps) = (s.doc.clone(), s.undo.len());
    run(&mut s, "joint.set_zero", json!({"joint": "J"}));
    assert_eq!(s.undo.len(), steps + 1);
    let (now, limits) = listed(&mut s, "J", 0);
    assert!(near(now, 0.0) && near(limits[0].as_f64().unwrap(), -30.0) && near(limits[1].as_f64().unwrap(), 120.0), "{now} {limits}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert_eq!(reopened.doc.assembly.joints, s.doc.assembly.joints);
    same_places(&s, &reopened, "reopened");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly, before.assembly);
}

/// Typed expressions keep their parameters: with the value, the offset and a limit following them,
/// a parameter change moves the arm as it did before. A second zero adds to the shift already
/// written, and going back to the first number gives the expressions back as they were typed.
#[test]
fn expressions_keep_following_their_parameters() {
    for (kind, unit) in [("slider", "mm"), ("revolute", "deg")] {
        let parameters = [("gap", 12), ("rest", 20), ("most", 90)].map(|(name, n)| (name, format!("{n} {unit}")));
        let mut plain = arm_at(kind, true, &parameters, Some(json!(["rest + gap"])));
        let held = if kind == "slider" { "offset" } else { "angle" };
        run(&mut plain, "joint.edit", json!({"joint": "J", held: "gap / 2"}));
        run(&mut plain, "joint.limits", json!({"joint": "J", "min": "-most", "max": "most"}));
        let typed = plain.doc.assembly.joints[0].exprs.clone();
        assert_eq!(typed.value(0), Some("rest + gap"));
        let mut zeroed = plain.scratch();
        run(&mut zeroed, "joint.set_zero", json!({"joint": "J"}));
        same_places(&plain, &zeroed, kind);
        assert_eq!(zeroed.doc.assembly.joints[0].exprs.value(0), Some(format!("(rest + gap) - 32 {unit}").as_str()));
        for changes in [json!({"gap": format!("18 {unit}")}), json!({"rest": format!("41 {unit}")}), json!({"most": format!("35 {unit}")})] {
            run(&mut plain, "parameters.change", json!({"changes": changes.clone()}));
            run(&mut zeroed, "parameters.change", json!({"changes": changes.clone()}));
            same_places(&plain, &zeroed, &format!("{kind} {changes}"));
        }
        let back = listed(&mut plain, "J", 0).0;
        run(&mut zeroed, "joint.set_zero", json!({"joint": "J", "to": 7}));
        same_places(&plain, &zeroed, "a second zero");
        run(&mut zeroed, "joint.set_zero", json!({"joint": "J", "to": back}));
        same_places(&plain, &zeroed, "the first number again");
        assert_eq!(zeroed.doc.assembly.joints[0].exprs, typed, "{kind}");
    }
}

/// Two arms on the base, `Turn` a revolute and `Slide` a slider, `Slide` driven by `Turn`.
fn linked(gears: bool) -> Session {
    let mut s = Session::default();
    for (name, x) in [("Base", 0.0), ("Dial", 10.0), ("Slide", 40.0)] {
        part(&mut s, name, [x, 0.0, 0.0]);
    }
    let g = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "phase", "expression": "3 mm"}));
    pin(&mut s, "revolute", "Turn", "Base", "Dial", Vec3::new(10.0, 0.0, 0.0), Vec3::Z);
    pin(&mut s, "slider", "Slide", "Base", "Slide", Vec3::new(40.0, 0.0, 0.0), Vec3::X);
    if gears {
        run(&mut s, "joint.rack_pinion", json!({"a": "Turn", "b": "Slide", "radius": 8}));
    } else {
        run(&mut s, "joint.motion_link", json!({"a": "Turn", "b": "Slide", "ratio": 0.5, "offset": "phase"}));
    }
    run(&mut s, "joint.drive", json!({"joint": "Turn", "value": 40}));
    s
}

/// The joint that drives a link and the one it sets can each have another zero: both parts stay,
/// and the driven one goes on following the same way. A link's typed offset follows its parameter.
#[test]
fn a_motion_link_keeps_the_driven_part_with_its_driver() {
    for gears in [false, true] {
        for joints in [vec!["Turn"], vec!["Slide"], vec!["Turn", "Slide"]] {
            let mut plain = linked(gears);
            let mut zeroed = plain.scratch();
            let what = format!("gears {gears} {joints:?}");
            for j in &joints {
                let r = run(&mut zeroed, "joint.set_zero", json!({"joint": j}));
                assert_eq!(r["shifted"]["motion_links"], json!([0]), "{what}: {r}");
                assert!(near(listed(&mut zeroed, j, 0).0, 0.0), "{what}");
            }
            same_places(&plain, &zeroed, &what);
            let by = if joints.contains(&"Turn") { 40.0 } else { 0.0 };
            for deg in [-75.0, 130.0, 400.0] {
                run(&mut plain, "joint.drive", json!({"joint": "Turn", "value": deg}));
                run(&mut zeroed, "joint.drive", json!({"joint": "Turn", "value": deg - by}));
                same_places(&plain, &zeroed, &format!("{what} at {deg}"));
            }
            for s in [&mut plain, &mut zeroed] {
                run(s, "parameters.change", json!({"changes": {"phase": "9 mm"}}));
            }
            same_places(&plain, &zeroed, &format!("{what}, phase changed"));
        }
    }
}

/// A screw links two values of one joint: either can have another zero.
#[test]
fn a_screw_keeps_its_nut_whichever_value_gets_the_zero() {
    let mut plain = arm("cylindrical", true);
    run(&mut plain, "joint.screw", json!({"joint": "J", "pitch": 6}));
    run(&mut plain, "joint.drive", json!({"joint": "J", "index": 0, "value": 200}));
    for value in ["angle", "distance"] {
        let (mut plain, mut zeroed) = (plain.scratch(), plain.scratch());
        run(&mut zeroed, "joint.set_zero", json!({"joint": "J", "value": value}));
        same_places(&plain, &zeroed, value);
        let by = if value == "angle" { 200.0 } else { 0.0 };
        run(&mut plain, "joint.drive", json!({"joint": "J", "index": 0, "value": 500}));
        run(&mut zeroed, "joint.drive", json!({"joint": "J", "index": 0, "value": 500.0 - by}));
        same_places(&plain, &zeroed, &format!("{value}, turned on"));
    }
}

/// An eccentric disc turning about Z and a bar it pushes along X. `turned_a`: the cam's joint has
/// the disc on its a side; `pushed_a`: the bar's joint has the bar there.
fn cam(turned_a: bool, pushed_a: bool) -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [-90.0, -90.0, -20.0]);
    let g = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Disc"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CamSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 30, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bar"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 5, "corner": [40, -2, 0]}));
    let sides = |swap: bool, part: &'static str| if swap { (part, "Base") } else { ("Base", part) };
    let (a, b) = sides(turned_a, "Disc");
    pin(&mut s, "revolute", "Cam", a, b, Vec3::ZERO, Vec3::Z);
    let (a, b) = sides(pushed_a, "Bar");
    pin(&mut s, "slider", "Push", a, b, Vec3::new(0.0, 0.0, 2.5), Vec3::X);
    run(&mut s, "joint.cam", json!({"a": "Cam", "b": "Push", "profile": {"sketch": "CamSketch"}}));
    s
}

/// A cam's table is measured from its joints' zeros, so another zero for either measures it again
/// and the bar rides the disc as before, whichever side of its joint each part is on.
#[test]
fn a_cam_keeps_pushing_its_follower_the_same_way() {
    for (turned_a, pushed_a) in [(false, false), (true, false), (false, true), (true, true)] {
        for joints in [vec!["Cam"], vec!["Push"], vec!["Push", "Cam"]] {
            let mut plain = cam(turned_a, pushed_a);
            // A whole number of degrees, as the table's samples are, so both read the same ones.
            run(&mut plain, "joint.drive", json!({"joint": "Cam", "value": 50}));
            let mut zeroed = plain.scratch();
            let what = format!("disc on a {turned_a}, bar on a {pushed_a}, {joints:?}");
            for j in &joints {
                run(&mut zeroed, "joint.set_zero", json!({"joint": j}));
                assert!(near(listed(&mut zeroed, j, 0).0, 0.0), "{what}");
            }
            same_places(&plain, &zeroed, &what);
            let by = if joints.contains(&"Cam") { 50.0 } else { 0.0 };
            for deg in [0.0, 90.0, 205.0, 333.0] {
                run(&mut plain, "joint.drive", json!({"joint": "Cam", "value": deg}));
                run(&mut zeroed, "joint.drive", json!({"joint": "Cam", "value": deg - by}));
                same_places(&plain, &zeroed, &format!("{what} at {deg}"));
            }
        }
    }
}

/// In a closed loop the driven crank and the joints that follow it can each have another zero.
#[test]
fn a_closed_loop_goes_on_as_it_did() {
    let (mut plain, ..) = four_bar();
    run(&mut plain, "joint.drive", json!({"joint": "Crank", "value": 35}));
    let mut zeroed = plain.scratch();
    for j in ["Crank", "Rocker", "Rocker pin"] {
        run(&mut zeroed, "joint.set_zero", json!({"joint": j}));
        same_places(&plain, &zeroed, j);
    }
    for deg in [60.0, 95.0, 130.0, 20.0] {
        run(&mut plain, "joint.drive", json!({"joint": "Crank", "value": deg}));
        run(&mut zeroed, "joint.drive", json!({"joint": "Crank", "value": deg - 35.0}));
        same_places(&plain, &zeroed, &format!("crank at {deg}"));
    }
}

/// A captured position and the one before it, and a drive not captured yet, are the same places
/// after the zero is set.
#[test]
fn captured_positions_stay_where_they_are() {
    let mut plain = arm("slider", true);
    run(&mut plain, "joint.drive", json!({"joint": "J", "value": 25}));
    run(&mut plain, "component.capture_position", json!({}));
    run(&mut plain, "joint.drive", json!({"joint": "J", "value": 60}));
    let mut zeroed = plain.scratch();
    let r = run(&mut zeroed, "joint.set_zero", json!({"joint": "J"}));
    assert_eq!(r["shifted"]["captured_positions"].as_array().map(Vec::len), Some(1), "{r}");
    same_places(&plain, &zeroed, "driven after the capture");
    for s in [&mut plain, &mut zeroed] {
        run(s, "component.revert_position", json!({}));
    }
    same_places(&plain, &zeroed, "reverted");
    assert!(near(listed(&mut zeroed, "J", 0).0, -35.0));

    // Never captured: the place before the drive is kept by the session, not the design.
    let mut plain = arm("slider", true);
    run(&mut plain, "joint.drive", json!({"joint": "J", "value": 25}));
    let mut zeroed = plain.scratch();
    run(&mut zeroed, "joint.set_zero", json!({"joint": "J"}));
    for s in [&mut plain, &mut zeroed] {
        run(s, "component.revert_position", json!({}));
    }
    same_places(&plain, &zeroed, "reverted, never captured");
}

/// An arm on a slider with a motion study, a kept trace along the joint and a simulator's drive.
fn studied() -> Session {
    let mut plain = arm("slider", true);
    run(&mut plain, "parameters.add", json!({"name": "far", "expression": "50 mm"}));
    run(
        &mut plain,
        "motion.study",
        json!({"name": "Push", "steps": 100, "keys": [{"joint": "J", "points": [[0, 10], [50, "far"], [100, 0]], "curves": [null, "far * (1 - t)"]}]}),
    );
    run(&mut plain, "joint.dynamics", json!({"joint": "J", "drive_stiffness": 100, "drive_target": 0.02}));
    let at = place(&plain, "Arm", Vec3::new(7.0, 3.0, 5.0));
    let p = json!({"occurrence": "Arm", "point": [at.x, at.y, at.z], "joint": "J", "from": 0, "to": "far", "samples": 3});
    run(&mut plain, "motion.trace.keep", p);
    run(&mut plain, "joint.drive", json!({"joint": "J", "value": 15}));
    plain
}

/// A motion study keyed with numbers, an expression and a formula plays the same, a trace along
/// the joint keeps its bounds' places, and a simulator's drive holds the same position.
#[test]
fn studies_traces_and_drive_targets_shift_with_the_value() {
    // Two designs, not a scratch copy: a copy doesn't refresh its traces.
    let (mut plain, mut zeroed) = (studied(), studied());
    let r = run(&mut zeroed, "joint.set_zero", json!({"joint": "J"}));
    assert_eq!(r["shifted"]["motion_studies"], json!(["Push"]), "{r}");
    assert_eq!(r["shifted"]["traces"].as_array().map(Vec::len), Some(1), "{r}");
    let target = zeroed.doc.assembly.joints[0].dynamics[0].unwrap().drive.unwrap().target;
    assert!((target - 0.005).abs() < 1e-12, "{target}");
    let wire = |s: &Session| -> Vec<Vec3> {
        let sketch = s.doc.assembly.traces[0].sketch;
        s.doc.sketch(sketch).unwrap().wires.iter().flat_map(|w| w.fit.clone()).collect()
    };
    let same_trace = |plain: &Session, zeroed: &Session| {
        let (a, b) = (wire(plain), wire(zeroed));
        assert!(!a.is_empty() && a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (*a - *b).length() < 1e-6), "{a:?}\n{b:?}");
    };
    same_trace(&plain, &zeroed);
    for far in ["50 mm", "70 mm"] {
        for s in [&mut plain, &mut zeroed] {
            run(s, "parameters.change", json!({"changes": {"far": far}}));
        }
        same_trace(&plain, &zeroed);
        for step in [0, 20, 50, 65, 100] {
            for s in [&mut plain, &mut zeroed] {
                run(s, "motion.play", json!({"study": "Push", "step": step}));
            }
            same_places(&plain, &zeroed, &format!("far {far} step {step}"));
        }
    }
}

/// A feature that reads the named value is listed and rebuilds with the new number.
#[test]
fn a_feature_that_reads_the_value_is_named_and_rebuilds() {
    let mut s = arm("slider", true);
    run(&mut s, "joint.drive", json!({"joint": "J", "value": 30}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J", "name": "slide"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "tall", "expression": "slide + 5 mm"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "tall", "corner": [100, 0, 0], "body_name": "Belt"}));
    let height = |s: &Session| {
        let st = s.model.state();
        let b = st.bodies.iter().find(|b| b.name == "Belt").unwrap();
        let bb = b.body.exact_bounds().unwrap();
        bb.max.z - bb.min.z
    };
    assert!(near(height(&s), 35.0));
    let (arm_at, steps) = (place(&s, "Arm", Vec3::ZERO), s.undo.len());
    let r = run(&mut s, "joint.set_zero", json!({"joint": "J", "to": "2 * 4 mm"}));
    let names: Vec<&str> = r["rebuilds"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(names.len(), 1, "{r}");
    assert!(near(height(&s), 13.0), "{}", height(&s));
    assert!((place(&s, "Arm", Vec3::ZERO) - arm_at).length() < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert!(near(height(&s), 35.0) && s.undo.len() == steps);
}

/// A value whose name places another part, directly or through a parameter, is refused: that part
/// would move. The message names the reader and what to use instead.
#[test]
fn a_value_that_places_another_part_is_refused() {
    for through in [false, true] {
        let mut s = linked(false);
        run(&mut s, "joint.delete", json!({"link": 0}));
        run(&mut s, "parameters.name_joint_value", json!({"joint": "Turn", "name": "turn"}));
        run(&mut s, "parameters.add", json!({"name": "reach", "expression": "turn / 1 deg * 1 mm"}));
        let value = if through { "reach" } else { "turn / 2 deg * 1 mm" };
        // Made again at the expression, which it then follows: `joint.drive` works one out once.
        run(&mut s, "joint.delete", json!({"joint": "Slide"}));
        let at = |o: &str| json!({"occurrence": o, "point": [40, 0, 0], "z": [1, 0, 0]});
        run(&mut s, "joint.create", json!({"type": "slider", "name": "Slide", "a": at("Base"), "b": at("Slide"), "flip": true, "values": [value]}));
        let e = refused(&mut s, json!({"joint": "Turn"}));
        assert!(e.contains("joint Slide (distance)") && e.contains("joint.motion_link"), "{e}");
        // The reader's own zero is free to set: nothing reads it.
        let at = place(&s, "Slide", Vec3::ZERO);
        run(&mut s, "joint.set_zero", json!({"joint": "Slide"}));
        assert!((place(&s, "Slide", Vec3::ZERO) - at).length() < 1e-9);
    }
}

/// [`linked`] without its link: the angle of `Turn`, 40 deg, is named `turn` and read by the
/// parameter `reach`, and the slider `Slide` is made again at `slide` when that is given.
fn named(reach: &str, slide: Option<&str>) -> Session {
    let mut s = linked(false);
    run(&mut s, "joint.delete", json!({"link": 0}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "Turn", "name": "turn"}));
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": reach}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    if let Some(slide) = slide {
        slide_at(&mut s, slide);
    }
    s
}

/// The slider `Slide` made again, at a value it then follows.
fn slide_at(s: &mut Session, value: &str) {
    run(s, "joint.delete", json!({"joint": "Slide"}));
    let at = |o: &str| json!({"occurrence": o, "point": [40, 0, 0], "z": [1, 0, 0]});
    run(s, "joint.create", json!({"type": "slider", "name": "Slide", "a": at("Base"), "b": at("Slide"), "flip": true, "values": [value]}));
}

/// A Capture Position that places another part by the value, as a joint's position or as a move,
/// directly or through a parameter, is refused by its name: the refresh would put the part there.
#[test]
fn a_captured_position_that_reads_the_value_is_refused() {
    for reads in ["turn / 1 deg * 1 mm", "reach"] {
        for joint in [false, true] {
            let mut s = named("turn / 1 deg * 1 mm", None);
            let capture = if joint {
                let slide = s.doc.assembly.joints.iter().find(|j| j.name == "Slide").unwrap().id;
                json!({"joints": [{"joint": slide, "values": [0], "exprs": [reads]}]})
            } else {
                json!({"moves": [{"occurrence": occ(&s, "Slide"), "translate": [reads, "0", "0"]}]})
            };
            run(&mut s, "component.capture_position", capture);
            let feature = s.doc.features.last().unwrap();
            let (id, name) = (feature.id, feature.name.clone());
            // Driven on: the joint's own expression goes, the capture keeps its own.
            run(&mut s, "joint.drive", json!({"joint": "Slide", "value": 10}));
            let e = refused(&mut s, json!({"joint": "Turn"}));
            assert!(e.contains(&format!("read by {name} (")) && e.contains("delete that Capture Position"), "{reads}: {e}");
            assert!(!joint || e.contains("Slide (distance)"), "{reads}: {e}");
            // Without the capture nothing reads it.
            run(&mut s, "timeline.delete", json!({"feature": id}));
            run(&mut s, "joint.set_zero", json!({"joint": "Turn"}));
        }
    }
}

/// A configuration row that is not active, or a motion study, that gives a parameter the value is
/// refused when that parameter places a part, and not when it only sizes a feature.
#[test]
fn a_configuration_or_a_study_that_places_a_part_by_the_value_is_refused() {
    for places in [true, false] {
        let make = || {
            let mut s = named("60 mm", places.then_some("reach"));
            if !places {
                run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "reach", "corner": [100, 0, 0], "body_name": "Belt"}));
            }
            s
        };
        let reads = "turn / 1 deg * 1 mm";
        let mut row = make();
        run(&mut row, "config.configure", json!({"params": ["reach"]}));
        run(&mut row, "config.row", json!({"name": "Follow", "values": {"param:reach": reads}}));
        assert_eq!(row.doc.configs.active.as_deref(), Some("Default"));
        let mut study = make();
        run(
            &mut study,
            "motion.study",
            json!({"name": "Play", "steps": 10, "keys": [{"joint": "Turn", "points": [[0, 0], [10, 5]]}],
                "params": [{"step": 5, "name": "reach", "value": reads}]}),
        );
        for (mut s, reader) in [(row, "configuration `Follow` (param:reach)"), (study, "motion study `Play` param `reach`")] {
            if places {
                let e = refused(&mut s, json!({"joint": "Turn"}));
                assert!(e.contains(reader) && e.contains("joint Slide (distance)"), "{e}");
            } else {
                let at = place(&s, "Dial", Vec3::ZERO);
                run(&mut s, "joint.set_zero", json!({"joint": "Turn"}));
                assert!((place(&s, "Dial", Vec3::ZERO) - at).length() < 1e-9, "{reader}");
            }
        }
    }
}

/// A sketch sized by the value has a driven dimension that places another part: refused.
#[test]
fn a_driven_dimension_that_follows_the_value_and_places_a_part_is_refused() {
    let mut s = named("60 mm", None);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [240, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "turn / 1 deg * 1 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    run(&mut s, "sketch.finish", json!({}));
    slide_at(&mut s, "diag");
    let e = refused(&mut s, json!({"joint": "Turn"}));
    assert!(e.contains("driven dimension diag") && e.contains("joint Slide (distance)"), "{e}");
    // Placed by something else, the sketch alone rebuilds, which is allowed.
    slide_at(&mut s, "reach");
    let r = run(&mut s, "joint.set_zero", json!({"joint": "Turn", "to": 25}));
    assert_eq!(r["rebuilds"].as_array().map(Vec::len), Some(1), "{r}");
}

/// [`refused`], with every part and body where it was.
#[track_caller]
fn refused_and_put_back(s: &mut Session, p: Value) -> String {
    let before = s.scratch();
    fn bodies(s: &Session) -> Vec<(String, [f64; 6])> {
        let bounds = |b: &solidcraft_doc::ModelBody| {
            let bb = b.body.exact_bounds().unwrap();
            (b.name.clone(), [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z])
        };
        s.model.state().bodies.iter().map(bounds).collect()
    }
    let was = bodies(s);
    let e = refused(s, p);
    same_places(&before, s, "refused");
    let now = bodies(s);
    assert_eq!(was.len(), now.len(), "{e}");
    for (a, b) in was.iter().zip(&now) {
        assert!(a.0 == b.0 && a.1.iter().zip(&b.1).all(|(x, y)| (x - y).abs() < 1e-9), "{a:?} is not back: {b:?}");
    }
    e
}

/// The arm on a slider at 30 mm, named `slide`, and a grounded Belt as tall as that.
fn belt() -> Session {
    let mut s = arm("slider", true);
    run(&mut s, "joint.drive", json!({"joint": "J", "value": 30}));
    run(&mut s, "parameters.name_joint_value", json!({"joint": "J", "name": "slide"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Belt", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "slide", "corner": [100, 0, 0], "name": "BeltBox"}));
    s
}

/// A number that a feature can't be built with is refused by the feature's name, also when a part
/// is joined to it: that joint loses its face and leaves the part where it was, so nothing moves.
#[test]
fn a_number_that_a_feature_cannot_be_built_with_is_refused() {
    for cap in [false, true] {
        let mut s = belt();
        if cap {
            part(&mut s, "Cap", [101.0, 1.0, 30.0]);
            let at = |o: &str| json!({"occurrence": o, "face": [102, 2, 30]});
            run(&mut s, "joint.create", json!({"type": "rigid", "name": "On top", "a": at("Belt"), "b": at("Cap")}));
        }
        assert!(s.joint_issues().is_empty());
        let e = refused_and_put_back(&mut s, json!({"joint": "J"}));
        assert!(e.contains("`BeltBox` can't be built") && e.contains("another number (`to`)") && e.contains("take `slide` out"), "cap {cap}: {e}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()) && s.joint_issues().is_empty(), "cap {cap}");
        if cap {
            let e = refused_and_put_back(&mut s, json!({"joint": "J", "to": 5}));
            assert!(e.contains("would move") && e.contains("Cap"), "{e}");
        } else {
            run(&mut s, "joint.set_zero", json!({"joint": "J", "to": 5}));
        }
    }
}

/// A feature that failed before is not this command's to refuse.
#[test]
fn a_feature_that_failed_before_is_no_reason_to_refuse() {
    let mut s = belt();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"corner": [0, 130, 0], "length": 40, "width": 20, "height": 10, "operation": "new", "name": "Gauge"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 140, 10]}, "project_edges": false, "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 5], [25, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature": "Gauge", "suppressed": true}));
    let failing = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect::<Vec<_>>();
    assert_eq!(failing(&s), ["Guide"]);
    let before = s.scratch();
    run(&mut s, "joint.set_zero", json!({"joint": "J", "to": 5}));
    assert_eq!(failing(&s), ["Guide"]);
    same_places(&before, &s, "with an older failure");
}

/// A part mirrored across a construction plane that the value places would move when the plane is
/// built again: refused, and the design is put back. Across a plane that stays, it is accepted.
#[test]
fn a_part_mirrored_across_a_plane_placed_by_the_value_is_refused() {
    for reads in [true, false] {
        let mut s = named("60 mm", None);
        part(&mut s, "Bracket", [80.0, 20.0, 0.0]);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let offset = if reads { "turn / 1 deg * 1 mm" } else { "40 mm" };
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": offset, "name": "Mid"}));
        // Something that reads the value in both, so that both rebuild.
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "turn / 1 deg * 1 mm", "corner": [200, 0, 0]}));
        let r = run(&mut s, "component.mirror", json!({"components": ["Bracket"], "plane": "Mid"}));
        let image = r["mirrored"][0]["name"].as_str().unwrap().to_string();
        let p = json!({"joint": "Turn", "to": 25});
        if reads {
            let e = refused_and_put_back(&mut s, p);
            assert!(e.contains(&image) && e.contains("would move") && e.contains("`Mid`"), "{e}");
        } else {
            let before = s.scratch();
            run(&mut s, "joint.set_zero", p);
            same_places(&before, &s, "the plane stays");
        }
    }
}

/// The copies of a component patterned along a sketch that the value sizes would move: refused.
#[test]
fn a_component_patterned_along_a_sketch_sized_by_the_value_is_refused() {
    let mut s = named("60 mm", None);
    part(&mut s, "Peg", [0.0, 0.0, 50.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 80]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "turn / 1 deg * 1 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 80}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"components": ["Peg"], "path_sketch": sketch, "path": ["l1", "l2"], "count": 3, "spacing": 30});
    let r = run(&mut s, "solid.pattern.path", path);
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "{r}");
    let e = refused_and_put_back(&mut s, json!({"joint": "Turn", "to": 25}));
    assert!(e.contains("Peg") && e.contains("would move"), "{e}");
}

/// A part driven away from a position that follows the value goes back there with Revert Position,
/// so the value can't get another zero until the part has a position of its own.
#[test]
fn a_position_to_revert_to_that_reads_the_value_is_refused() {
    let mut s = named("turn / 1 deg * 1 mm", Some("reach"));
    run(&mut s, "joint.drive", json!({"joint": "Slide", "value": 10}));
    let e = refused_and_put_back(&mut s, json!({"joint": "Turn"}));
    assert!(e.contains("Slide (distance (before capture))") && e.contains("make it again at a number"), "{e}");
    // As the message says.
    slide_at(&mut s, "10 mm");
    let before = s.scratch();
    run(&mut s, "joint.set_zero", json!({"joint": "Turn"}));
    same_places(&before, &s, "at a number of its own");
}

/// A sketch that has nothing to do with the value places a part by a driven dimension: accepted,
/// though it comes after a feature that rebuilds.
#[test]
fn a_driven_dimension_of_an_unrelated_sketch_is_no_reason_to_refuse() {
    let mut s = named("60 mm", None);
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "turn / 1 deg * 1 mm", "corner": [100, 0, 0], "body_name": "Belt"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [240, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
    run(&mut s, "sketch.finish", json!({}));
    slide_at(&mut s, "diag");
    let before = s.scratch();
    let r = run(&mut s, "joint.set_zero", json!({"joint": "Turn", "to": 25}));
    assert_eq!(r["rebuilds"].as_array().map(Vec::len), Some(1), "{r}");
    same_places(&before, &s, "the other sketch stays");
}

/// A rule that keeps a parameter in a range reads nothing: accepted. One that switches a feature by
/// the number is refused by its name.
#[test]
fn a_rule_is_refused_when_it_reads_the_value_and_not_when_it_gives_a_range() {
    let mut s = named("turn / 1 deg * 1 mm", None);
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": "reach", "corner": [100, 0, 0], "body_name": "Belt"}));
    let belt = s.doc.features.last().unwrap().id;
    run(&mut s, "config.configure", json!({"params": ["reach"]}));
    run(
        &mut s,
        "config.rule",
        json!({"rule": {"id": "span", "name": "Span", "condition": {"type": "always"},
            "effect": {"type": "parameter_range", "parameter": "reach", "minimum": "5 mm", "maximum": "50 mm"}}}),
    );
    run(&mut s, "joint.set_zero", json!({"joint": "Turn", "to": 25}));
    run(
        &mut s,
        "config.rule",
        json!({"rule": {"id": "short", "name": "Short", "condition": {"type": "parameter", "parameter": "reach", "operator": "gt", "expression": "100 mm"},
            "effect": {"type": "drive_suppression", "feature": belt, "value": true}}}),
    );
    let e = refused_and_put_back(&mut s, json!({"joint": "Turn", "to": 20}));
    assert!(e.contains("rule `Short`") && !e.contains("rule `Span`"), "{e}");
}

/// A position that has the number already: no expression is rewritten and there is no undo step.
#[test]
fn a_zero_where_it_is_already_changes_nothing() {
    for (kind, unit, held) in [("slider", "mm", "offset"), ("revolute", "deg", "angle")] {
        let parameters = [("gap", format!("12 {unit}")), ("rest", format!("0 {unit}"))];
        let mut s = arm_at(kind, true, &parameters, Some(json!(["rest"])));
        run(&mut s, "joint.edit", json!({"joint": "J", held: "gap / 2"}));
        for typed in ["gap / 2".to_string(), format!("(gap / 2) + 30 {unit}")] {
            let (before, steps) = (s.doc.clone(), s.undo.len());
            let r = run(&mut s, "joint.set_zero", json!({"joint": "J"}));
            assert!(near(r["shift"].as_f64().unwrap(), 0.0), "{r}");
            assert_eq!(s.doc, before, "{kind}");
            assert_eq!(s.undo.len(), steps, "{kind}");
            let exprs = &s.doc.assembly.joints[0].exprs;
            assert_eq!(if kind == "slider" { &exprs.offset } else { &exprs.angle }.as_deref(), Some(typed.as_str()));
            // The next round starts from a zero that was set.
            run(&mut s, "joint.drive", json!({"joint": "J", "value": 30}));
            run(&mut s, "joint.set_zero", json!({"joint": "J"}));
        }
    }
}

/// The shift is written as the number it is: 15, not the 14.999999999999998 that 15 degrees are
/// after a turn into radians and back.
#[test]
fn a_shift_is_written_without_rounding_digits() {
    for deg in [15, 60] {
        let mut s = arm_at("revolute", true, &[("gap", "12 deg".into()), ("rest", format!("{deg} deg"))], Some(json!(["rest"])));
        run(&mut s, "joint.edit", json!({"joint": "J", "angle": "gap / 2"}));
        run(&mut s, "joint.set_zero", json!({"joint": "J"}));
        let exprs = &s.doc.assembly.joints[0].exprs;
        assert_eq!(exprs.value(0), Some(format!("(rest) - {deg} deg").as_str()));
        assert_eq!(exprs.angle.as_deref(), Some(format!("(gap / 2) + {deg} deg").as_str()));
    }
}

/// What has no place for the shift is refused, unchanged, with the reason and another way.
#[test]
fn refusals_say_why_and_what_to_do_instead() {
    let e = refused(&mut arm("ball", true), json!({"joint": "J", "value": "pitch"}));
    assert!(e.contains("ball joint") && e.contains("joint.edit a, b"), "{e}");
    let e = refused(&mut arm("rigid", true), json!({"joint": "J"}));
    assert!(e.contains("has no value") && e.contains("joint.edit"), "{e}");
    let e = refused(&mut arm("cylindrical", true), json!({"joint": "J"}));
    assert!(e.contains("angle, distance"), "{e}");
    let e = refused(&mut arm("slider", true), json!({"joint": "J", "value": "angle"}));
    assert!(e.contains("its values are distance"), "{e}");
    let mut s = arm("slider", true);
    let e = refused(&mut s, json!({"joint": "J", "value": 1}));
    assert!(e.contains("no value 1"), "{e}");
    run(&mut s, "joint.edit", json!({"joint": "J", "suppressed": true}));
    let e = refused(&mut s, json!({"joint": "J"}));
    assert!(e.contains("unsuppress it first"), "{e}");
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    part(&mut s, "Arm", [7.0, 3.0, 5.0]);
    let g = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
    pin(&mut s, "parallel", "Side", "Base", "Arm", Vec3::ZERO, Vec3::Z);
    let e = refused(&mut s, json!({"joint": "Side", "value": "z"}));
    assert!(e.contains("is a relation") && e.contains("use a revolute"), "{e}");
}
