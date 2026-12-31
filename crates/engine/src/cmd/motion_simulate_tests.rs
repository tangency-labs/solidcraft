//! `motion.simulate` against closed forms: a bar swinging on a hinge (compound pendulum
//! period), a free block falling, two bars geared together, and inputs it must refuse.

use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

const G: f64 = 9806.65;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

/// A component with one box, grounded or not.
fn part(s: &mut Session, name: &str, grounded: bool, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
}

/// A bar 10 × 10 × 100 mm hanging from a hinge about Y at `(x, 0, 0)`, its top face's centre.
fn bar(s: &mut Session, name: &str, x: f64) {
    part(s, name, false, [10.0, 10.0, 100.0], [x - 5.0, -5.0, -100.0]);
    run(
        s,
        "joint.create",
        json!({"type": "revolute", "name": format!("{name} hinge"), "flip": true,
               "a": {"occurrence": "Frame", "point": [x, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": name, "point": [x, 0, 0], "z": [0, 1, 0]}}),
    );
}

fn frame(s: &mut Session) {
    part(s, "Frame", true, [200.0, 20.0, 20.0], [-50.0, 10.0, 0.0]);
}

/// A joint whose frames and moving cube's centre are at the world origin.
fn joint_at(kind: &str, values: &[f64]) -> (Session, u64) {
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Ball", false, [10.0; 3], [-5.0; 3]);
    let joint = run(
        &mut s,
        "joint.create",
        json!({"type":kind, "name":"Test joint", "flip":true,
               "a":{"occurrence":"Frame", "point":[0,0,0], "z":[0,0,1], "x":[1,0,0]},
               "b":{"occurrence":"Ball", "point":[0,0,0], "z":[0,0,1], "x":[1,0,0]}}),
    )["joint"]
        .as_u64()
        .unwrap();
    run(&mut s, "joint.drive", json!({"joint":joint, "values":values}));
    (s, joint)
}

fn check_stationary_ball(values: [f64; 3], expected_axes: [[f64; 3]; 3]) {
    let (mut s, joint) = joint_at("ball", &values);
    let listed = run(&mut s, "joint.list", json!({}));
    let listed = listed["joints"].as_array().unwrap().iter().find(|j| j["id"] == joint).unwrap();
    for (i, value) in values.iter().enumerate() {
        assert!((num(&listed["values"][i]["value"]) - value).abs() < 1e-8, "{listed}");
    }
    let (doc, model, pending, undo) = (s.doc.clone(), s.model.state(), s.pending_moves.clone(), s.undo.len());
    let r = run(&mut s, "motion.simulate", json!({"duration":0.002, "output_interval":0.001, "gravity":[0,0,0]}));
    assert_eq!(r["joints"], json!([joint]));
    assert_eq!(r["samples"].as_array().map(Vec::len), Some(3));
    for sample in r["samples"].as_array().unwrap() {
        let pose = &sample["groups"][0];
        for i in 0..3 {
            assert!(num(&pose["origin"][i]).abs() < 1e-8, "{pose}");
        }
        for (key, expected) in ["x", "y", "z"].into_iter().zip(expected_axes) {
            for (i, want) in expected.iter().enumerate() {
                assert!((num(&pose[key][i]) - want).abs() < 1e-8, "{values:?}: {pose}");
            }
        }
        // Report the document's yaw, pitch and roll coordinates.
        assert_eq!(sample["joints"][0]["joint"], joint);
        for (i, want) in values.iter().enumerate() {
            assert!((num(&sample["joints"][0]["values"][i]) - want).abs() < 1e-6, "{values:?}: {sample}");
        }
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "simulation replaced the document");
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()), "simulation replaced the model");
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn a_ball_joint_reports_its_z_turn_in_joint_list_coordinates() {
    // A right-handed 90° turn about Z is yaw=90, pitch=roll=0 in joint.list.
    check_stationary_ball([90.0, 0.0, 0.0], [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
}

#[test]
fn ball_joint_reports_preserve_negative_pitch_and_whole_turn_branches() {
    // Pure X and Y turns also need the document's Z-Y-Z coordinates.
    check_stationary_ball([-90.0, 90.0, 90.0], [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]]);
    check_stationary_ball([0.0, 90.0, 0.0], [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]);
    // Keep the branch the design started on, including either Euler singularity.
    for values in [[20.0_f64, -40.0, 10.0], [450.0, 30.0, -390.0], [450.0, 0.0, -360.0], [35.0, 180.0, -25.0]] {
        let radians = values.map(f64::to_radians);
        let pose = solidcraft_doc::joints::motion(solidcraft_doc::joints::JointKind::Ball, &radians);
        let axes = [0, 1, 2].map(|col| [pose[col][0], pose[col][1], pose[col][2]]);
        check_stationary_ball(values, axes);
    }
}

#[test]
fn ball_reporting_refuses_degrees_that_would_overflow() {
    let (s, joint) = joint_at("ball", &[0.0; 3]);
    let (model, mut map) = super::model_of(&s, solidcraft_kernel::api::record::Vec3::ZERO).unwrap();
    let trajectory = solidcraft_dynamics::simulate(&model, &solidcraft_dynamics::Settings::rk4(0.001, 0.001, 0.001)).unwrap();
    let first = &trajectory.samples[0];
    // The reusable inverse can return finite radians whose degree representation overflows.
    // Inject that internal branch directly; public joint commands already bound their values.
    map.initial_values.insert(joint, vec![f64::MAX / 4.0, 0.0, 0.0]);
    let mut near = std::collections::BTreeMap::new();
    let error = super::sample(&map, first, first, &[], &mut near).unwrap_err().to_string();
    assert!(error.contains("invalid values") && error.contains(&joint.to_string()), "{error}");
    assert!(near.is_empty(), "a rejected sample must not update the Ball branch");
}

#[test]
fn scalar_joint_reports_preserve_the_initial_whole_turn() {
    for (kind, values, origin) in [
        ("revolute", vec![450.0], [0.0, 0.0, 0.0]),
        ("cylindrical", vec![450.0, 12.0], [0.0, 0.0, 12.0]),
        ("planar", vec![5.0, -7.0, 450.0], [5.0, -7.0, 0.0]),
    ] {
        let (mut s, joint) = joint_at(kind, &values);
        let listed = run(&mut s, "joint.list", json!({}));
        let listed = listed["joints"].as_array().unwrap().iter().find(|j| j["id"] == joint).unwrap();
        for (i, want) in values.iter().enumerate() {
            assert!((num(&listed["values"][i]["value"]) - want).abs() < 1e-8, "{kind}: {listed}");
        }
        let (doc, model, pending, undo) = (s.doc.clone(), s.model.state(), s.pending_moves.clone(), s.undo.len());
        let r = run(&mut s, "motion.simulate", json!({"duration":0.002, "output_interval":0.001, "gravity":[0,0,0]}));
        for sample in r["samples"].as_array().unwrap() {
            let pose = &sample["groups"][0];
            for (key, want) in ["origin", "x", "y", "z"].into_iter().zip([origin, [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]) {
                for (i, want) in want.iter().enumerate() {
                    assert!((num(&pose[key][i]) - want).abs() < 1e-8, "{kind}: {pose}");
                }
            }
            assert_eq!(sample["joints"][0]["joint"], joint);
            for (i, want) in values.iter().enumerate() {
                assert!((num(&sample["joints"][0]["values"][i]) - want).abs() < 1e-6, "{kind}: {sample}");
            }
        }
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
        assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()));
        assert_eq!(s.pending_moves, pending);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn simulation_keeps_the_joint_lateral_offsets_and_mate_transform() {
    let (mut s, joint) = joint_at("revolute", &[0.0]);
    run(&mut s, "joint.edit", json!({"joint":joint, "offset_x":12, "offset_y":-7, "offset":5, "angle":30}));
    let listed = run(&mut s, "joint.list", json!({}));
    let listed = listed["joints"].as_array().unwrap().iter().find(|j| j["id"] == joint).unwrap();
    assert_eq!(listed["offset_xy"], json!([12.0, -7.0]));
    assert_eq!(listed["frame_a"]["origin"], json!([12.0, -7.0, 0.0]));
    let (doc, model, pending, undo) = (s.doc.clone(), s.model.state(), s.pending_moves.clone(), s.undo.len());
    let occurrence = s.doc.occurrences.iter().find(|o| !o.grounded).unwrap().id;
    let placed = solidcraft_doc::joints::occurrence_world(&s.doc, occurrence);
    let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
    let expected = [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0], [12.0, -7.0, 5.0]];
    for (col, want) in expected.iter().enumerate() {
        for (i, want) in want.iter().enumerate() {
            assert!((placed[col][i] - want).abs() < 1e-8, "fixture placement: {placed:?}");
        }
    }
    let r = run(&mut s, "motion.simulate", json!({"duration":0.002, "output_interval":0.001, "gravity":[0,0,0]}));
    for sample in r["samples"].as_array().unwrap() {
        let pose = &sample["groups"][0];
        for (key, want) in ["x", "y", "z", "origin"].into_iter().zip(expected) {
            for (i, want) in want.iter().enumerate() {
                assert!((num(&pose[key][i]) - want).abs() < 1e-8, "simulation moved a correctly placed joint: {pose}");
            }
        }
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo);
}

/// The compound pendulum's period at small amplitude `a` (rad): 2π√(I_pivot / (m g d)), with
/// I_pivot = m(10² + 100²)/12 + m·50², d = 50, lengthened by a²/16.
fn bar_period(a: f64) -> f64 {
    let i = (100.0 + 10_000.0) / 12.0 + 2500.0;
    TAU * (i / (G * 50.0)).sqrt() * (1.0 + a * a / 16.0)
}

fn joint_value(sample: &Value, k: usize) -> f64 {
    num(&sample["joints"][k]["values"][0])
}

fn mean_period(r: &Value, k: usize) -> f64 {
    let samples = r["samples"].as_array().unwrap();
    let mut crossings = Vec::new();
    for w in samples.windows(2) {
        let (a, b) = (joint_value(&w[0], k), joint_value(&w[1], k));
        if a < 0.0 && b >= 0.0 {
            let (ta, tb) = (num(&w[0]["time"]), num(&w[1]["time"]));
            crossings.push(ta + (tb - ta) * a / (a - b));
        }
    }
    assert!(crossings.len() >= 3, "too few crossings: {crossings:?}");
    (crossings.last().unwrap() - crossings.first().unwrap()) / (crossings.len() - 1) as f64
}

#[test]
fn a_bar_on_a_hinge_swings_at_the_compound_pendulum_period() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Bar", 0.0);
    run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 2}));
    let before = s.doc.occurrences.clone();
    let r = run(&mut s, "motion.simulate", json!({"duration": 3.0, "step": 0.001, "output_interval": 0.001}));
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(1), "{}", r["groups"]);
    assert_eq!(r["joints"].as_array().map(Vec::len), Some(1));
    // The run starts where the joint is, in the units joint.list gives.
    let first = &r["samples"][0];
    assert!((joint_value(first, 0) - 2.0).abs() < 1e-6, "{}", first["joints"]);
    let measured = mean_period(&r, 0);
    let expected = bar_period(2f64.to_radians());
    assert!((measured - expected).abs() < 2e-4 * expected, "period {measured} vs {expected}");
    // The amplitude holds (no energy lost) and the hinge holds.
    let peak = r["samples"].as_array().unwrap().iter().map(|x| joint_value(x, 0).abs()).fold(0.0, f64::max);
    assert!((peak - 2.0).abs() < 1e-3, "{peak}");
    assert!(num(&r["max_constraint_error"]) < 1e-8);
    // Saved replies using the previous field name remain readable.
    let mut legacy = r.clone();
    let fields = legacy.as_object_mut().unwrap();
    let residual = fields.remove("max_constraint_error").unwrap();
    fields.insert("max_constraint_error_mm".into(), residual);
    let decoded: super::SimulateResult = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.max_constraint_error, num(&r["max_constraint_error"]));
    let encoded = serde_json::to_value(decoded).unwrap();
    assert!(encoded.get("max_constraint_error").is_some());
    assert!(encoded.get("max_constraint_error_mm").is_none());
    // The bar's frame (its component's origin, at the world origin) lies on the hinge axis, so
    // it turns there without moving.
    let pose = &r["samples"][1000]["groups"][0];
    let o = [num(&pose["origin"][0]), num(&pose["origin"][1]), num(&pose["origin"][2])];
    assert!(o.iter().all(|c| c.abs() < 1e-6), "the bar's frame origin is on the hinge axis: {o:?}");
    // Read-only: nothing in the design moved.
    assert_eq!(s.doc.occurrences, before);
}

#[test]
fn a_free_block_falls_freely() {
    let mut s = Session::default();
    part(&mut s, "Block", false, [10.0, 20.0, 30.0], [0.0, 0.0, 0.0]);
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.5, "output_interval": 0.05}));
    let samples = r["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 11);
    for smp in samples {
        let t = num(&smp["time"]);
        let pose = &smp["groups"][0];
        assert!((num(&pose["origin"][2]) + 0.5 * G * t * t).abs() < 1e-6, "t={t}: {pose}");
        assert!(num(&pose["origin"][0]).abs() < 1e-9 && num(&pose["z"][2]) > 1.0 - 1e-12);
        // Kinetic energy gained = potential lost (J).
        let e = &smp["energy"];
        let e0 = &samples[0]["energy"];
        let total = |e: &Value| num(&e["kinetic"]) + num(&e["potential"]);
        assert!((total(e) - total(e0)).abs() < 1e-9, "{e} vs {e0}");
    }
    // Gravity can be given, here along +X at 1000 mm/s².
    let r = run(&mut s, "motion.simulate", json!({"duration": 1.0, "output_interval": 0.5, "gravity": [1000, 0, 0]}));
    assert!((num(&r["samples"][2]["groups"][0]["origin"][0]) - 500.0).abs() < 1e-6, "{}", r["samples"][2]);
}

#[test]
fn closure_between_output_samples_is_checked_for_both_motion_commands() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Left", 0.0);
    bar(&mut s, "Right", 60.0);
    run(&mut s, "joint.gear", json!({"a":"Left hinge","b":"Right hinge","ra":20,"rb":10}));
    // The shafts agree at both reported instants, but the follower makes a
    // quarter turn and comes back while the driver is held still.
    let mut sim = json!({"duration":1.0, "output_interval":1.0, "step":0.01, "gravity":[0,0,0], "drives":[
        {"joint":"Left hinge","profile":{"type":"constant","value":0}},
        {"joint":"Right hinge","profile":{"type":"table","points":[[0,0],[0.5,90],[1,0]]}}
    ]});
    let loads = |params: &Value| json!({"occurrence":"Left", "simulation":params});
    for (cmd, params) in [("motion.simulate", sim.clone()), ("motion.load_case", loads(&sim))] {
        let error = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("came apart") && error.contains("Right hinge") && error.contains("require_closure: false"), "{cmd}: {error}");
    }
    sim["require_closure"] = json!(false);
    let diagnostic = run(&mut s, "motion.simulate", sim.clone());
    assert_eq!(diagnostic["samples"].as_array().unwrap().len(), 2);
    assert!(diagnostic["max_constraint_error"].as_f64().unwrap() < 1e-6);
    assert!(diagnostic["warnings"].to_string().contains("came apart"));
    let part = run(&mut s, "motion.load_case", loads(&sim));
    assert_eq!(part["balance"]["complete"], false);
    assert!(part["warnings"].to_string().contains("came apart"));
}

#[test]
fn geared_bars_keep_their_ratio() {
    // Two equal bars hinged 60 mm apart, geared 10 : 20: the second turns −0.5 of the first.
    // Both swing as one pendulum whose inertia and gravity stiffness are each 1.25 of a bar's,
    // so the period is a single bar's.
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Left", 0.0);
    bar(&mut s, "Right", 60.0);
    run(&mut s, "joint.gear", json!({"a": "Left hinge", "b": "Right hinge", "ra": 10, "rb": 20}));
    run(&mut s, "joint.drive", json!({"joint": "Left hinge", "value": 2}));
    let r = run(&mut s, "motion.simulate", json!({"duration": 2.0, "output_interval": 0.002}));
    assert_eq!(r["links"], json!([0]));
    for smp in r["samples"].as_array().unwrap() {
        let (a, b) = (joint_value(smp, 0), joint_value(smp, 1));
        assert!((b + 0.5 * a).abs() < 1e-6, "t={}: {a} and {b}", smp["time"]);
    }
    let first = &r["samples"][0];
    assert!((joint_value(first, 0) - 2.0).abs() < 1e-6 && (joint_value(first, 1) + 1.0).abs() < 1e-6, "{}", first["joints"]);
    let measured = mean_period(&r, 0);
    let expected = bar_period(2f64.to_radians());
    assert!((measured - expected).abs() < 1e-3 * expected, "period {measured} vs {expected}");
}

#[test]
fn a_geared_follower_rides_its_stop_and_the_link_gives_way() {
    // The gear asks the right bar past a narrow limit, and the design clamps it there. The
    // run starts with the follower at its limit (`at_stop`, and a warning names the link);
    // the left bar falls and the follower follows the gear back inside its range until the
    // gear asks past the other end, where the link gives way and the left bar swings on.
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Left", 0.0);
    bar(&mut s, "Right", 60.0);
    run(&mut s, "joint.gear", json!({"a": "Left hinge", "b": "Right hinge", "ra": 10, "rb": 20}));
    run(&mut s, "joint.limits", json!({"joint": "Right hinge", "min": -17, "max": 17}));
    run(&mut s, "joint.drive", json!({"joint": "Left hinge", "value": 90}));
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.5, "output_interval": 0.05}));
    assert_eq!(r["links"], json!([0]));
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("sits at a stop"))), "{warnings:?}");
    let samples = r["samples"].as_array().unwrap();
    let first = samples.first().unwrap();
    assert!((joint_value(first, 1) + 17.0).abs() < 1e-6, "{}", first["joints"]);
    assert!(first["joints"][1]["at_stop"][0] == json!(true), "{}", first["joints"]);
    let mut gave_way = false;
    let mut driver_at_contact = 0.0;
    for smp in samples {
        let (a, b) = (joint_value(smp, 0), joint_value(smp, 1));
        assert!((-17.0 - 1e-6..=17.0 + 1e-6).contains(&b), "t={}: {b}", smp["time"]);
        if b >= 17.0 - 1e-6 {
            if !gave_way {
                driver_at_contact = a;
            }
            gave_way = true;
        } else if !gave_way {
            // The gear holds: b = −0.5·a + 28°, until the follower reaches its other limit.
            assert!((b + 0.5 * a - 28.0).abs() < 1e-4, "t={}: {a} and {b}", smp["time"]);
        }
    }
    assert!(gave_way, "the gear never asked past the other end");
    // The left bar swings on past the contact; nothing locks.
    let last = samples.last().unwrap();
    assert!((joint_value(last, 0) - driver_at_contact).abs() > 1.0, "the driver froze at the contact: {}", last["joints"]);
}
#[test]
fn unsupported_joints_are_named() {
    let mut s = Session::default();
    frame(&mut s);
    part(&mut s, "Pin", false, [10.0, 10.0, 10.0], [-5.0, -5.0, -10.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "pin_slot", "name": "Slot", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Pin", "point": [0, 0, 0], "z": [0, 1, 0]}}),
    );
    let e = s.execute("motion.simulate", &json!({"duration": 0.1})).unwrap_err().to_string();
    assert!(e.contains("not supported yet") && e.contains("Slot"), "{e}");
}

#[test]
fn saved_limits_stop_a_joint_in_the_run() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Bar", 0.0);
    run(&mut s, "joint.limits", json!({"joint":"Bar hinge","min":0,"max":90}));
    // The joint solver clamps the drive to the limit, so the run starts there.
    run(&mut s, "joint.drive", json!({"joint":"Bar hinge","value":2}));
    let before = s.doc.occurrences.clone();
    let r = run(&mut s, "motion.simulate", json!({"duration":0.5, "output_interval":0.01}));
    let samples = r["samples"].as_array().unwrap();
    assert!(samples.len() > 10);
    let mut at_stop = 0;
    for smp in samples {
        let v = joint_value(smp, 0);
        assert!((-1e-6..=90.0 + 1e-6).contains(&v), "value {v} outside the limits: {smp}");
        at_stop += usize::from(smp["joints"][0]["at_stop"].as_array().is_some_and(|f| f.first() == Some(&json!(true))));
    }
    assert!(at_stop > 0, "the bar never sat at a limit: {r}");
    // The bar falls from the horizontal limit onto the lower one and rests there.
    let last = samples.last().unwrap();
    assert!(joint_value(last, 0).abs() < 1e-6, "{}", last["joints"]);
    assert_eq!(s.doc.occurrences, before, "the run leaves the design in place");

    // A suppressed joint does not constrain the moving body, so its stored limits do not apply.
    run(&mut s, "joint.edit", json!({"joint":"Bar hinge","suppressed":true}));
    let r = run(&mut s, "motion.simulate", json!({"duration":0.001}));
    assert_eq!(r["joints"], json!([]));

    // Nor does a joint between two grounded groups constrain a body being simulated.
    run(&mut s, "occurrence.ground", json!({"occurrence":"Bar:1","grounded":true}));
    run(&mut s, "joint.edit", json!({"joint":"Bar hinge","suppressed":false}));
    part(&mut s, "Free", false, [10.0, 10.0, 10.0], [100.0, 0.0, 0.0]);
    let r = run(&mut s, "motion.simulate", json!({"duration":0.001}));
    assert_eq!(r["joints"], json!([]));
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(1));
}

#[test]
fn a_drive_asking_past_a_saved_limit_follows_it_to_the_limit() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    let l = 0.05;
    run(&mut s, "joint.limits", json!({"joint": "Arm hinge", "min": 0, "max": 45}));
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 1.5, "step": 0.001, "output_interval": 0.05,
        "drives": [{"joint": "Arm hinge", "profile": {"type": "ramp", "from": 0, "to": 60, "duration": 1.0}}]}),
    );
    let samples = r["samples"].as_array().unwrap();
    assert!(samples.len() > 10);
    let mut held = 0;
    for smp in samples {
        let t = num(&smp["time"]);
        let (angle, _, _) = ramp60(t);
        // The drive follows the ramp inside the limits and holds at 45° past them.
        let want = angle.to_degrees().min(45.0);
        let got = joint_value(smp, 0);
        assert!((got - want).abs() < 1e-6, "t={t}: {got} vs {want}: {smp}");
        if angle.to_degrees() > 45.0 {
            held += 1;
            assert!(smp["joints"][0]["at_stop"][0] == json!(true), "t={t}: {smp}");
            // Holding the arm at 45° takes gravity's torque about the hinge, in N·m.
            let hold = -m * G_SI * l * (45.0_f64).to_radians().det_cos();
            let effort = num(&smp["drives"][0]["effort"]);
            assert!((effort - hold).abs() < 1e-4, "t={t}: {effort} vs {hold}");
        }
    }
    assert!(held > 5, "the drive never asked past the limit: {r}");
    assert_eq!(r["samples"].as_array().map(Vec::len), Some(31));
}

#[test]
fn hostile_parameters_are_refused() {
    let mut s = Session::default();
    // Nothing to simulate: the command is disabled.
    assert!(s.execute("motion.simulate", &json!({"duration": 1.0})).is_err());
    frame(&mut s);
    // Everything grounded: still disabled.
    assert!(s.execute("motion.simulate", &json!({"duration": 1.0})).is_err());
    bar(&mut s, "Bar", 0.0);
    for p in [
        json!({}),
        json!({"duration": 0}),
        json!({"duration": -1}),
        json!({"duration": "long"}),
        json!({"duration": 1e9}),
        json!({"duration": 1, "step": 0}),
        json!({"duration": 1, "step": -0.1}),
        json!({"duration": 1, "output_interval": -1}),
        json!({"duration": 1, "gravity": [1, 2]}),
        json!({"duration": 1, "gravity": [1e300, 0, 0]}),
        json!({"duration": 3600, "step": 1e-4}),
        json!({"duration": 1000, "step": 1e-3, "output_interval": 1e-3}),
    ] {
        assert!(s.execute("motion.simulate", &p).is_err(), "{p} should be refused");
    }
    // An output interval shorter than the step is taken as the step.
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.1, "step": 0.05, "output_interval": 0.01}));
    assert_eq!(r["samples"].as_array().map(Vec::len), Some(3));
}

// ---- Drives, forces, reactions and the summary (#24141) ----

/// Standard gravity, m/s².
const G_SI: f64 = 9.80665;

/// A horizontal arm 100 × 10 × 10 mm along +X, hinged about Y at the origin (`Arm hinge`): angle 0
/// is horizontal and a positive angle turns the tip down.
fn arm(s: &mut Session) {
    frame(s);
    part(s, "Arm", false, [100.0, 10.0, 10.0], [0.0, -5.0, -5.0]);
    run(
        s,
        "joint.create",
        json!({"type": "revolute", "name": "Arm hinge", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Arm", "point": [0, 0, 0], "z": [0, 1, 0]}}),
    );
}

fn mass_of(r: &Value) -> f64 {
    num(&r["groups"][0]["mass_kg"])
}

/// The arm's inertia about its hinge, kg·m²: a box 0.1 × 0.01 about its axis, 0.05 m off it.
fn arm_inertia(m: f64) -> f64 {
    m * ((0.1_f64 * 0.1 + 0.01 * 0.01) / 12.0 + 0.05 * 0.05)
}

fn arm_mass(s: &mut Session) -> f64 {
    mass_of(&run(s, "motion.simulate", json!({"duration": 0.01})))
}

/// The cycloidal ramp of 60° over one second at time `t`: angle, rate and acceleration (rad).
fn ramp60(t: f64) -> (f64, f64, f64) {
    let span = 60.0_f64.to_radians();
    if t >= 1.0 {
        return (span, 0.0, 0.0);
    }
    let w = TAU * t;
    (span * (t - w.det_sin() / TAU), span * (1.0 - w.det_cos()), span * TAU * w.det_sin())
}

fn keys(v: &Value) -> std::collections::BTreeSet<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

/// `base` with the keys of `extra` set.
fn with(base: Value, extra: Value) -> Value {
    let mut p = base;
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

fn ramp_run(s: &mut Session, extra: Value) -> Value {
    let p = json!({"duration": 1.0, "step": 0.001, "output_interval": 0.05,
        "drives": [{"joint": "Arm hinge", "profile": {"type": "ramp", "from": 0, "to": 60, "duration": 1.0}}]});
    run(s, "motion.simulate", with(p, extra))
}

#[test]
fn a_ramp_drive_is_followed_and_reports_the_torque_and_reactions_it_takes() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    let (l, inertia) = (0.05, arm_inertia(m));
    let minimal = run(&mut s, "motion.simulate", json!({"duration": 0.01}));
    let r = ramp_run(&mut s, json!({"include_reactions": true}));
    // Drives add warnings of their own only when something is wrong.
    assert_eq!(r.get("warnings"), minimal.get("warnings"));
    let samples = r["samples"].as_array().unwrap();
    assert!(samples.len() > 10);
    let energy_at = |smp: &Value| num(&smp["energy"]["kinetic"]) + num(&smp["energy"]["potential"]);
    for smp in samples {
        let t = num(&smp["time"]);
        let (angle, rate, accel) = ramp60(t);
        assert!((joint_value(smp, 0) - angle.to_degrees()).abs() < 1e-6, "t={t}: {}", smp["joints"]);
        // What the drive takes: I·α against gravity's torque m·g·L·cos θ, in N·m.
        let drive = &smp["drives"][0];
        assert_eq!(drive["joint"], r["joints"][0]);
        assert_eq!(drive["index"], 0);
        let want = inertia * accel - m * G_SI * l * angle.det_cos();
        assert!((num(&drive["effort"]) - want).abs() < 1e-4, "t={t}: {} vs {want}", drive["effort"]);
        assert!((num(&drive["velocity"]) - rate.to_degrees()).abs() < 1e-4, "t={t}: {drive}");
        assert!((num(&drive["power_w"]) - num(&drive["effort"]) * num(&drive["velocity"]).to_radians()).abs() < 1e-9, "t={t}: {drive}");
        // The hinge carries what keeps the centre of mass (L from it) on its path, against gravity.
        let (c, sn) = (angle.det_cos(), angle.det_sin());
        let ax = -l * c * rate * rate - l * sn * accel;
        let az = l * sn * rate * rate - l * c * accel;
        let reaction = &smp["reactions"][0];
        assert_eq!(reaction["joint"], r["joints"][0]);
        assert!((num(&reaction["force"][0]) - m * ax).abs() < 1e-3, "t={t}: {reaction}");
        assert!(num(&reaction["force"][1]).abs() < 1e-3, "t={t}: {reaction}");
        assert!((num(&reaction["force"][2]) - m * (az + G_SI)).abs() < 1e-3, "t={t}: {reaction}");
        assert!(num(&reaction["torque"][0]).abs() < 1e-4 && num(&reaction["torque"][2]).abs() < 1e-4, "t={t}: {reaction}");
        // The work put in is the energy gained.
        let gained = energy_at(smp) - energy_at(&samples[0]);
        assert!((num(&smp["energy"]["input"]) - gained).abs() < 1e-4, "t={t}: {}", smp["energy"]);
    }
    assert!(num(&samples[0]["energy"]["input"]).abs() < 1e-9);
    assert_eq!(r["summary"]["drives"].as_array().map(Vec::len), Some(1), "{}", r["summary"]);
    // The reply fits its output schema.
    let schema = crate::schema::output_schema_for::<super::SimulateResult>();
    assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &r), "{r}");
    // Falling free, the arm turns the way the drive's positive angle goes.
    let free = run(&mut s, "motion.simulate", json!({"duration": 0.2, "output_interval": 0.1}));
    assert!(joint_value(&free["samples"][2], 0) > 1.0, "{}", free["samples"][2]);
}

#[test]
fn a_linear_drive_takes_only_gravitys_torque() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 1.0, "output_interval": 0.1,
               "drives": [{"joint": "Arm hinge", "profile": {"type": "linear", "rate": 30}}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        assert!((joint_value(smp, 0) - 30.0 * t).abs() < 1e-6, "t={t}");
        let want = -m * G_SI * 0.05 * (30.0 * t).to_radians().det_cos();
        assert!((num(&smp["drives"][0]["effort"]) - want).abs() < 1e-4, "t={t}: {}", smp["drives"]);
    }
}

#[test]
fn a_drive_may_start_away_from_the_joint_and_says_so() {
    let mut s = Session::default();
    arm(&mut s);
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.5, "output_interval": 0.1,
               "drives": [{"joint": "Arm hinge", "profile": {"type": "ramp", "from": 10, "to": 20, "duration": 0.5}}]}),
    );
    assert!((joint_value(&r["samples"][0], 0) - 10.0).abs() < 1e-6, "{}", r["samples"][0]);
    assert!(r["warnings"].to_string().contains("starts at"), "{}", r["warnings"]);
    assert!(!r["warnings"].to_string().contains(" deg"), "{}", r["warnings"]);
}

#[test]
fn a_table_drive_holds_its_points() {
    let mut s = Session::default();
    arm(&mut s);
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 1.0, "output_interval": 0.1,
               "drives": [{"joint": "Arm hinge", "profile": {"type": "table", "points": [[0, 0], [0.5, 20], [1.0, 20]]}}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        assert!((joint_value(smp, 0) - 40.0 * t.min(0.5)).abs() < 1e-6, "t={t}: {}", smp["joints"]);
    }
}

#[test]
fn a_driven_angle_counts_from_the_first_key_even_if_it_starts_on_another_turn() {
    let mut s = Session::default();
    arm(&mut s);
    let params = json!({"duration":1.0, "output_interval":0.1, "step":0.001, "gravity":[0,0,0],
        "drives":[{"joint":"Arm hinge","profile":{"type":"table","points":[[0,450],[1,810]]}}]});
    let run = run(&mut s, "motion.simulate", params);
    let samples = run["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 11);
    for sample in samples {
        let t = num(&sample["time"]);
        assert!((joint_value(sample, 0) - (450.0 + 360.0 * t)).abs() < 1e-6, "{sample}");
        assert!((num(&sample["drives"][0]["velocity"]) - 360.0).abs() < 1e-6, "{sample}");
    }
}

#[test]
fn a_motion_study_drives_the_joint() {
    let mut s = Session::default();
    arm(&mut s);
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 45]]}]}));
    let base = json!({"duration": 1.0, "output_interval": 0.1});
    let r = run(&mut s, "motion.simulate", with(base.clone(), json!({"drives": [{"study": "Swing"}]})));
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        assert!((joint_value(smp, 0) - 45.0 * t).abs() < 1e-6, "t={t}: {}", smp["joints"]);
    }
    assert!(!r["warnings"].to_string().contains("starts at"), "the study starts where the joint is: {}", r["warnings"]);
    // The top-level `study` is the same drive.
    let same = run(&mut s, "motion.simulate", with(base.clone(), json!({"study": "Swing"})));
    assert_eq!(same, r);
    // A study stretched over two seconds is half done after one.
    let slow = run(&mut s, "motion.simulate", with(base, json!({"drives": [{"study": "Swing", "duration": 2.0}]})));
    let last = slow["samples"].as_array().unwrap().last().unwrap().clone();
    assert!((joint_value(&last, 0) - 22.5).abs() < 1e-6, "{last}");
}

#[test]
fn a_study_drive_follows_the_easing_of_each_segment() {
    let mut s = Session::default();
    arm(&mut s);
    // 0 to 40 degrees easing in and out, on to 60 easing in, back to 40 easing out.
    run(
        &mut s,
        "motion.study",
        json!({"name": "Swing", "steps": 30, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 40], [20, 60], [30, 40]], "easings": ["ease_in_out", "ease_in", "ease_out"]}]}),
    );
    let r = run(&mut s, "motion.simulate", json!({"duration": 3.0, "output_interval": 0.25, "study": "Swing"}));
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        let want = if t <= 1.0 {
            40.0 * t * t * (3.0 - 2.0 * t)
        } else if t <= 2.0 {
            40.0 + 20.0 * (t - 1.0) * (t - 1.0)
        } else {
            60.0 - 20.0 * (1.0 - (3.0 - t) * (3.0 - t))
        };
        assert!((joint_value(smp, 0) - want).abs() < 1e-6, "t={t}: {} != {want}", joint_value(smp, 0));
    }
    // The drive's speed at the middle of the first segment is 1.5 times the straight line's.
    let mid = &r["samples"][2];
    assert!((num(&mid["drives"][0]["velocity"]) - 60.0).abs() < 1e-6, "{mid}");
}

#[test]
fn a_study_segment_no_drive_can_follow_is_refused_by_name() {
    let mut s = Session::default();
    arm(&mut s);
    for (segment, said) in [(json!({"curves": ["30 deg * t * t"]}), "formula"), (json!({"easings": ["step"]}), "instant jump")] {
        let mut key = json!({"joint": "Arm hinge", "points": [[0, 0], [10, 30]]});
        key.as_object_mut().unwrap().extend(segment.as_object().unwrap().clone());
        run(&mut s, "motion.study", json!({"name": said, "steps": 10, "keys": [key]}));
        let e = s.execute("motion.simulate", &json!({"duration": 1.0, "study": said})).unwrap_err().to_string();
        assert!(e.contains("Arm hinge") && e.contains("from step 0 to 10") && e.contains(said), "{e}");
    }
    // A step segment that holds its value is no jump.
    run(
        &mut s,
        "motion.study",
        json!({"name": "Hold", "steps": 10, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 0]], "easings": ["step"]}]}),
    );
    let r = run(&mut s, "motion.simulate", json!({"duration": 1.0, "study": "Hold"}));
    assert!(joint_value(r["samples"].as_array().unwrap().last().unwrap(), 0).abs() < 1e-9, "{r}");
}

#[test]
fn a_study_drive_says_that_it_leaves_out_parameter_keys() {
    let mut s = Session::default();
    arm(&mut s);
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "10 mm"}));
    run(
        &mut s,
        "motion.study",
        json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 30]]}], "params": [{"step": 5, "name": "reach", "value": "20 mm"}]}),
    );
    let r = run(&mut s, "motion.simulate", json!({"duration": 1.0, "study": "Swing"}));
    assert!(r["warnings"].to_string().contains("parameter keys are not applied"), "{}", r["warnings"]);
}

#[test]
fn a_constant_motor_accelerates_the_arm_by_torque_over_inertia() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    let inertia = arm_inertia(m);
    let torque = 0.05;
    // The light arm turns several times, past 100 rad/s: a finer step keeps the integration
    // error well below the tolerance, which grows with the angle turned.
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.2, "step": 1e-4, "output_interval": 0.02, "gravity": [0, 0, 0],
               "forces": [{"type": "motor", "joint": "Arm hinge", "effort": {"type": "constant", "value": torque}}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        let angle = 0.5 * torque / inertia * t * t;
        let tol = 1e-5_f64.max(1e-6 * angle.to_degrees());
        assert!((joint_value(smp, 0) - angle.to_degrees()).abs() < tol, "t={t}: {}", smp["joints"]);
        // The work the motor put in is its torque times the angle turned, in J.
        let work = torque * angle;
        assert!((num(&smp["energy"]["input"]) - work).abs() < 1e-6_f64.max(1e-6 * work), "t={t}: {}", smp["energy"]);
        assert!(smp.get("drives").is_none() && smp.get("reactions").is_none(), "{smp}");
    }
    assert!(r["summary"]["joints"].as_array().map(Vec::len) == Some(1) && r["summary"].get("drives").is_none(), "{}", r["summary"]);
}

#[test]
fn a_joint_spring_oscillates_at_its_natural_period_and_rests_at_its_rest_angle() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    run(&mut s, "joint.drive", json!({"joint": "Arm hinge", "value": 10}));
    // 1 N·m/rad: I·θ'' = −k·θ, period 2π√(I/k).
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 2.0, "step": 0.001, "output_interval": 0.002, "gravity": [0, 0, 0],
               "forces": [{"type": "joint_spring", "joint": "Arm hinge", "stiffness": 1.0}]}),
    );
    let expected = TAU * arm_inertia(m).sqrt();
    let measured = mean_period(&r, 0);
    assert!((measured - expected).abs() < 1e-3 * expected, "period {measured} vs {expected}");
    // Started at its rest angle, it stays there.
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.5, "output_interval": 0.1, "gravity": [0, 0, 0],
               "forces": [{"type": "joint_spring", "joint": "Arm hinge", "stiffness": 1.0, "damping": 0.1, "rest": 10}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        assert!((joint_value(smp, 0) - 10.0).abs() < 1e-6, "{}", smp["joints"]);
    }
}

#[test]
fn a_spring_to_the_ground_oscillates_a_free_block_at_its_natural_period() {
    let mut s = Session::default();
    part(&mut s, "Block", false, [10.0, 20.0, 30.0], [0.0, 0.0, 0.0]);
    let m = mass_of(&run(&mut s, "motion.simulate", json!({"duration": 0.01})));
    // The block's centre is at (5, 10, 15). The spring runs from the ground at (−95, 10, 15) to
    // it: 100 mm long, 90 mm free, 0.01 N/mm = 10 N/m, so the block rests 10 mm nearer the
    // ground and swings about it with ω = √(k/m).
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 1.0, "step": 0.001, "output_interval": 0.02, "gravity": [0, 0, 0],
               "forces": [{"type": "spring", "a": {"occurrence": 0, "point": [-95, 10, 15]},
                           "b": {"occurrence": "Block", "point": [5, 10, 15]},
                           "stiffness": 0.01, "free_length": 90}]}),
    );
    let omega = (10.0 / m).sqrt();
    // A spring does no work on the run: its stored energy is reported (10 mm at 10 N/m: 0.5 mJ), its input is not.
    let e0 = &r["samples"][0]["energy"];
    assert!(
        (num(&e0["spring"]) - 0.5 * 10.0 * 0.01_f64.det_powi(2)).abs() < 1e-9 && num(&e0["dissipated"]) == 0.0 && e0.get("input").is_none(),
        "{e0}"
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        let pose = &smp["groups"][0];
        assert!((num(&pose["origin"][0]) - (-10.0 + 10.0 * (omega * t).det_cos())).abs() < 1e-3, "t={t}: {pose}");
        assert!(num(&pose["origin"][1]).abs() < 1e-6 && num(&pose["origin"][2]).abs() < 1e-6, "t={t}: {pose}");
        assert!(num(&pose["z"][2]) > 1.0 - 1e-9, "t={t}: {pose}");
    }
}

#[test]
fn a_load_balances_gravity_or_turns_the_arm() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    // Gravity's torque m·g·0.05·cos θ is cancelled, at every angle, by m·g/2 up at the tip (0.1·cos θ).
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 1.0, "output_interval": 0.1,
               "forces": [{"type": "load", "occurrence": "Arm", "point": [100, 0, 0], "force": [0, 0, m * G_SI / 2.0]}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        assert!(joint_value(smp, 0).abs() < 1e-6, "{}", smp["joints"]);
    }
    // A torque load about +Y with no gravity is a motor's constant torque.
    let torque = 0.05;
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.2, "step": 1e-4, "output_interval": 0.05, "gravity": [0, 0, 0],
               "forces": [{"type": "load", "occurrence": "Arm", "torque": [0, torque, 0]}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        let angle = 0.5 * torque / arm_inertia(m) * t * t;
        let tol = 1e-5_f64.max(1e-6 * angle.to_degrees());
        assert!((joint_value(smp, 0) - angle.to_degrees()).abs() < tol, "t={t}: {}", smp["joints"]);
    }
}

#[test]
fn the_adaptive_integrator_keeps_the_pendulum_period() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Bar", 0.0);
    run(&mut s, "joint.drive", json!({"joint": "Bar hinge", "value": 2}));
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 3.0, "output_interval": 0.001, "integrator": {"type": "adaptive", "rel_tol": 1e-9, "abs_tol": 1e-9}}),
    );
    let expected = bar_period(2f64.to_radians());
    let measured = mean_period(&r, 0);
    assert!((measured - expected).abs() < 2e-4 * expected, "period {measured} vs {expected}");
    let peak = r["samples"].as_array().unwrap().iter().map(|x| joint_value(x, 0).abs()).fold(0.0, f64::max);
    assert!((peak - 2.0).abs() < 1e-3, "{peak}");
    assert!(num(&r["max_constraint_error"]) < 1e-8);
}

#[test]
fn joint_dynamics_damp_the_joint_only_when_asked_and_limits_warn_drives() {
    let mut s = Session::default();
    arm(&mut s);
    let m = arm_mass(&mut s);
    let inertia = arm_inertia(m);
    let motor = json!({"duration": 0.5, "output_interval": 0.05, "gravity": [0, 0, 0],
        "forces": [{"type": "motor", "joint": "Arm hinge", "effort": {"type": "constant", "value": 0.05}}]});
    let before = run(&mut s, "motion.simulate", motor.clone());
    // An effort limit of half gravity's torque on the level arm, which the ramp below needs at its start.
    let effort_limit = m * G_SI * 0.05 / 2.0;
    run(&mut s, "joint.dynamics", json!({"joint": "Arm hinge", "damping": 0.05, "effort": effort_limit, "velocity": 0.5}));
    // Without the flag the joint dynamics change nothing, and a run without drives has no limit warnings.
    assert_eq!(run(&mut s, "motion.simulate", motor.clone()), before);
    let r = run(&mut s, "motion.simulate", with(motor, json!({"use_joint_dynamics": true})));
    // I·ω' = τ − c·ω: θ = (τ/c)·(t − (I/c)(1 − e^(−c·t/I))).
    let (tau, c) = (0.05, 0.05);
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        let angle = tau / c * (t - inertia / c * (1.0 - (-c * t / inertia).det_exp()));
        assert!((joint_value(smp, 0) - angle.to_degrees()).abs() < 1e-4, "t={t}: {}", smp["joints"]);
    }
    // A ramp that needs more than that effort and 0.5 rad/s is allowed, with a warning for each.
    let r = ramp_run(&mut s, json!({}));
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("effort limit") && warnings.contains("velocity limit"), "{warnings}");
}

#[test]
fn the_summary_holds_the_peaks_and_rms_values_and_summary_only_drops_the_samples() {
    let mut s = Session::default();
    arm(&mut s);
    let full = ramp_run(&mut s, json!({"include_reactions": true}));
    let only = ramp_run(&mut s, json!({"summary_only": true}));
    assert_eq!(only["samples"], json!([]));
    assert_eq!(only["summary"], full["summary"]);
    assert_eq!(only["steps"], full["steps"]);
    let samples = full["samples"].as_array().unwrap();
    let n = samples.len() as f64;
    let series = |pick: &dyn Fn(&Value) -> f64| -> (f64, f64) {
        let v: Vec<f64> = samples.iter().map(pick).collect();
        (v.iter().fold(0.0_f64, |a, x| a.max(x.abs())), (v.iter().map(|x| x * x).sum::<f64>() / n).sqrt())
    };
    let size = |v: &Value| (0..3).map(|i| num(&v[i]).det_powi(2)).sum::<f64>().sqrt();
    let joint = &full["summary"]["joints"][0];
    let (max, rms) = series(&|smp| size(&smp["reactions"][0]["force"]));
    assert!((num(&joint["max_force_n"]) - max).abs() < 1e-9 && (num(&joint["rms_force_n"]) - rms).abs() < 1e-9, "{joint}");
    let (max, rms) = series(&|smp| size(&smp["reactions"][0]["torque"]));
    assert!((num(&joint["max_torque_nm"]) - max).abs() < 1e-9 && (num(&joint["rms_torque_nm"]) - rms).abs() < 1e-9, "{joint}");
    let drive = &full["summary"]["drives"][0];
    assert_eq!(drive["joint"], full["joints"][0]);
    let (max, rms) = series(&|smp| num(&smp["drives"][0]["effort"]));
    assert!((num(&drive["max_effort"]) - max).abs() < 1e-9 && (num(&drive["rms_effort"]) - rms).abs() < 1e-9, "{drive}");
    let (max, rms) = series(&|smp| num(&smp["drives"][0]["power_w"]));
    assert!((num(&drive["max_power_w"]) - max).abs() < 1e-9 && (num(&drive["rms_power_w"]) - rms).abs() < 1e-9, "{drive}");
}

#[test]
fn the_whole_result_can_be_written_to_a_file() {
    let mut s = Session::default();
    arm(&mut s);
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-simulate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("run.json");
    let r = ramp_run(&mut s, json!({"summary_only": true, "output_path": path.to_string_lossy()}));
    assert_eq!(r["samples"], json!([]));
    assert_eq!(r["output_path"], json!(path.to_string_lossy()));
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(written["samples"].as_array().map(Vec::len).unwrap_or(0) > 10, "{written}");
    assert_eq!(written["summary"], r["summary"]);
    // For an agent the file lands only inside its folders.
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        let outside = dir.join("outside.json");
        let e = s.execute("motion.simulate", &json!({"duration": 0.1, "output_path": outside.to_string_lossy()})).unwrap_err();
        assert!(e.to_string().contains("outside the folders this agent may use"), "{e}");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_call_without_the_new_parameters_replies_as_before() {
    let mut s = Session::default();
    arm(&mut s);
    let minimal = run(&mut s, "motion.simulate", json!({"duration": 0.2, "output_interval": 0.05}));
    let want: std::collections::BTreeSet<String> =
        ["groups", "joints", "links", "max_constraint_error", "redundant_equations", "samples", "steps"].iter().map(|k| k.to_string()).collect();
    let mut got = keys(&minimal);
    got.remove("warnings");
    assert_eq!(got, want);
    for smp in minimal["samples"].as_array().unwrap() {
        let sample_keys: Vec<String> = keys(smp).into_iter().collect();
        assert_eq!(sample_keys, ["energy", "groups", "joints", "time"]);
        let energy_keys: Vec<String> = keys(&smp["energy"]).into_iter().collect();
        assert_eq!(energy_keys, ["kinetic", "potential"]);
    }
    // Every new parameter at its default is no change at all.
    let explicit = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.2, "output_interval": 0.05, "integrator": "rk4", "drives": [], "forces": [],
               "include_reactions": false, "summary_only": false, "use_joint_dynamics": false}),
    );
    assert_eq!(explicit, minimal);
}

#[test]
fn drives_and_forces_that_cannot_be_made_are_refused() {
    let mut s = Session::default();
    arm(&mut s);
    let constant = json!({"type": "constant", "value": 1});
    for extra in [
        json!({"drives": [{"joint": "Nope", "profile": constant}]}),
        json!({"drives": [{"joint": "Arm hinge", "index": 1, "profile": constant}]}),
        json!({"drives": [{"joint": "Arm hinge", "profile": {"type": "ramp", "from": 0, "to": 1, "duration": 0}}]}),
        json!({"drives": [{"joint": "Arm hinge", "profile": constant}, {"joint": "Arm hinge", "profile": constant}]}),
        json!({"drives": [{"joint": "Arm hinge"}]}),
        json!({"drives": [{"joint": "Arm hinge", "profile": {"type": "table", "points": [[1, 0], [0, 1]]}}]}),
        json!({"drives": [{"study": "Nope"}]}),
        json!({"study": "Nope"}),
        json!({"forces": [{"type": "joint_spring", "joint": "Arm hinge", "stiffness": -1}]}),
        json!({"forces": [{"type": "load", "occurrence": "Frame", "force": [0, 0, 1]}]}),
        json!({"forces": [{"type": "load", "occurrence": "Nope", "force": [0, 0, 1]}]}),
        json!({"forces": [{"type": "spring", "a": {"occurrence": "Nope"}, "b": {"occurrence": "Arm"}, "stiffness": 1, "free_length": 1}]}),
        json!({"forces": [{"type": "motor", "joint": "Arm hinge", "index": 2, "effort": constant}]}),
        json!({"integrator": "euler"}),
        json!({"integrator": {"type": "adaptive", "min_step": 1, "max_step": 0.1}}),
        json!({"output_path": ""}),
    ] {
        let p = with(json!({"duration": 0.1}), extra);
        assert!(s.execute("motion.simulate", &p).is_err(), "{p} should be refused");
    }
}

#[test]
fn a_study_with_two_keys_at_one_step_cannot_be_driven() {
    let mut s = Session::default();
    arm(&mut s);
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 30]]}]}));
    s.doc_mut().assembly.studies[0].keys[0].points = vec![(0.0, 0.0), (5.0, 0.1), (5.0, 0.2), (10.0, 0.5)];
    let e = s.execute("motion.simulate", &json!({"duration": 1.0, "drives": [{"study": "Swing"}]})).unwrap_err().to_string();
    assert!(e.contains("Swing") && e.contains("Arm hinge") && e.contains("two keys at step 5"), "{e}");
}

#[test]
fn a_linear_drive_without_a_value_starts_at_the_joint() {
    let mut s = Session::default();
    arm(&mut s);
    run(&mut s, "joint.drive", json!({"joint": "Arm hinge", "value": 20}));
    let r = run(
        &mut s,
        "motion.simulate",
        json!({"duration": 0.5, "output_interval": 0.1, "drives": [{"joint": "Arm hinge", "profile": {"type": "linear", "rate": 10}}]}),
    );
    for smp in r["samples"].as_array().unwrap() {
        let t = num(&smp["time"]);
        assert!((joint_value(smp, 0) - (20.0 + 10.0 * t)).abs() < 1e-6, "t={t}: {}", smp["joints"]);
    }
    assert!(!r["warnings"].to_string().contains("starts at"), "{}", r["warnings"]);
}

#[test]
fn joint_dynamics_alone_report_spring_and_dissipated_energy_but_no_input() {
    let mut s = Session::default();
    arm(&mut s);
    run(&mut s, "joint.dynamics", json!({"joint": "Arm hinge", "damping": 0.05}));
    let r = run(&mut s, "motion.simulate", json!({"duration": 0.5, "output_interval": 0.1, "use_joint_dynamics": true}));
    let samples = r["samples"].as_array().unwrap();
    for smp in samples {
        assert!(
            smp["energy"].get("spring").is_some() && smp["energy"].get("dissipated").is_some() && smp["energy"].get("input").is_none(),
            "{}",
            smp["energy"]
        );
    }
    assert!(num(&samples.last().unwrap()["energy"]["dissipated"]) > 0.0, "{}", samples.last().unwrap()["energy"]);
}

#[test]
fn a_run_with_contact_sets_enabled_warns_that_it_does_not_use_them() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Bar", 0.0);
    let run_it = |s: &mut Session| run(s, "motion.simulate", json!({"duration":0.002, "output_interval":0.001, "gravity":[0,0,0]}));
    let says = |r: &Value| r["warnings"].as_array().is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|m| m.contains("does not use them"))));
    assert!(!says(&run_it(&mut s)));
    // Making a set turns contact sets on.
    run(&mut s, "contact.create", json!({"occurrences": ["Frame", "Bar"]}));
    assert!(says(&run_it(&mut s)));
    run(&mut s, "contact.enable_sets", json!({"enabled": false}));
    assert!(!says(&run_it(&mut s)), "contact sets turned off say nothing");
    run(&mut s, "contact.enable_sets", json!({}));
    assert!(says(&run_it(&mut s)));
    run(&mut s, "contact.disable_all", json!({}));
    assert!(!says(&run_it(&mut s)));
}

/// A motion link to a suppressed joint was refused as tying to "one inside a rigid group".
#[test]
fn a_link_to_a_joint_that_is_not_simulated_is_refused_for_what_holds_it() {
    let mut s = Session::default();
    frame(&mut s);
    bar(&mut s, "Left", 0.0);
    bar(&mut s, "Right", 60.0);
    run(&mut s, "joint.gear", json!({"a": "Left hinge", "b": "Right hinge", "ra": 10, "rb": 20}));
    for name in ["Left hinge", "Right hinge"] {
        run(&mut s, "joint.edit", json!({"joint": name, "suppressed": true}));
        let e = s.execute("motion.simulate", &json!({"duration": 0.1})).unwrap_err().to_string();
        assert!(e.contains(&format!("motion link 0 ties a simulated joint to the suppressed joint `{name}`")), "{e}");
        run(&mut s, "joint.edit", json!({"joint": name, "suppressed": false}));
    }
    run(&mut s, "motion.simulate", json!({"duration": 0.1}));
    // A joint between two grounded parts holds nothing that moves.
    part(&mut s, "Stand", true, [10.0, 10.0, 10.0], [135.0, -5.0, -10.0]);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Stand hinge", "flip": true,
               "a": {"occurrence": "Frame", "point": [140, 0, 0], "z": [0, 1, 0]},
               "b": {"occurrence": "Stand", "point": [140, 0, 0], "z": [0, 1, 0]}}),
    );
    run(&mut s, "joint.delete", json!({"link": 0}));
    run(&mut s, "joint.motion_link", json!({"a": "Stand hinge", "b": "Left hinge", "ratio": 1}));
    let e = s.execute("motion.simulate", &json!({"duration": 0.1})).unwrap_err().to_string();
    assert!(e.contains("motion link 0 ties a simulated joint to one between fixed parts"), "{e}");
}
