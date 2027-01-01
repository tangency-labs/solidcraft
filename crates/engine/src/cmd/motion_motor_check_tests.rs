//! `motion.motor_check` (#44185) against numbers worked out by hand from `V = R·I + Ke·ω` and
//! `T = Kt·I`, with Kt = 0.1 N·m/A, Ke = 0.1 V·s/rad and R = 2 Ω unless a test says otherwise.

use std::f64::consts::{PI, TAU};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

const CMD: &str = "motion.motor_check";
/// 100 rad/s in deg/s.
const HUNDRED: f64 = 18000.0 / PI;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn refused(s: &mut Session, params: Value) -> String {
    s.execute(CMD, &params).expect_err("must be refused").to_string()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn near(v: &Value, want: f64, within: f64) {
    let v = num(v);
    assert!((v - want).abs() <= within, "{v} is not {want}");
}

fn part(s: &mut Session, name: &str, grounded: bool, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
}

/// The rotor of #44183, `count` times, 50 mm apart along Z: a box 120 × 12 × 12 mm on a joint
/// `kind` along +Z through the middle of its end face, on a fixed frame.
fn rotors(kind: &str, count: usize) -> Session {
    let mut s = Session::default();
    part(&mut s, "Frame", true, [20.0, 20.0, 20.0], [-50.0, -10.0, 0.0]);
    for i in 0..count {
        let (name, z) = (format!("Rotor {}", i + 1), 50.0 * i as f64);
        part(&mut s, &name, false, [120.0, 12.0, 12.0], [0.0, -6.0, z - 6.0]);
        run(
            &mut s,
            "joint.create",
            json!({"type": kind, "name": format!("Axis {}", i + 1), "flip": true,
                   "a": {"occurrence": "Frame", "point": [0, 0, z], "z": [0, 0, 1]},
                   "b": {"occurrence": name, "point": [0, 0, z], "z": [0, 0, 1]}}),
        );
    }
    s
}

/// The run of `seconds` in which every rotor turns at 100 rad/s, against `loads` N·m on each
/// (constant when one number, else [s, N·m] points).
fn spinning(seconds: f64, loads: &[Value]) -> Value {
    let drives: Vec<Value> =
        (1..=loads.len()).map(|i| json!({"joint": format!("Axis {i}"), "profile": {"type": "linear", "rate": HUNDRED}})).collect();
    let forces: Vec<Value> = loads
        .iter()
        .enumerate()
        .map(|(i, load)| {
            // A load on the shaft pushes back.
            let effort = match load.as_array() {
                Some(points) => {
                    json!({"type": "table", "points": points.iter().map(|p| json!([p[0], -num(&p[1])])).collect::<Vec<_>>()})
                }
                None => json!({"type": "constant", "value": -num(load)}),
            };
            json!({"type": "motor", "joint": format!("Axis {}", i + 1), "effort": effort})
        })
        .collect();
    json!({"duration": seconds, "output_interval": 0.0005, "step": 0.0005, "gravity": [0, 0, 0], "drives": drives, "forces": forces})
}

fn motor() -> Value {
    json!({"torque_constant": 0.1, "back_emf_constant": 0.1, "resistance": 2})
}

fn axis(i: usize) -> Value {
    json!({"joint": format!("Axis {i}"), "motor": motor()})
}

fn text(list: &Value) -> String {
    list.as_array().map(|l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

/// The issue's first check: 0.4 N·m at 100 rad/s takes 4 A and 18 V. From 12 V there is 1 A:
/// 0.1 N·m, and a run that asks for just that gets 10 W of shaft power for 2 W in the winding.
#[test]
fn a_motor_short_of_voltage_is_named_from_its_first_instant() {
    let mut s = rotors("revolute", 1);
    let before = s.doc.clone();
    let r =
        run(&mut s, CMD, json!({"simulation": spinning(0.1, &[json!(0.4)]), "axes": [axis(1)], "supply": {"voltage": 12}, "include_samples": true}));
    assert_eq!(s.doc, before, "the design does not change");
    let a = &r["axes"][0];
    assert_eq!((&r["feasible"], &a["feasible"], &a["source"]), (&json!(false), &json!(false), &json!("drive")));
    for sample in a["samples"].as_array().unwrap() {
        near(&sample["joint_effort"], 0.4, 1e-9);
        near(&sample["speed_rad_s"], 100.0, 1e-9);
        near(&sample["current_a"], 4.0, 1e-8);
        near(&sample["voltage_v"], 18.0, 1e-8);
        near(&sample["available_current_a"], 1.0, 1e-9);
        near(&sample["available_torque_nm"], 0.1, 1e-9);
    }
    let first = &r["first_infeasible"];
    assert_eq!((&first["axis"], &first["name"], &first["limit"]), (&json!(0), &json!("Axis 1"), &json!("voltage")));
    assert_eq!((&first["first_sample"], &first["last_sample"]), (&json!(0), &json!(200)));
    near(&first["start_s"], 0.0, 0.0);
    near(&first["end_s"], 0.1, 1e-12);
    near(&first["required"], 18.0, 1e-8);
    near(&first["available"], 12.0, 0.0);
    assert!(text(&r["warnings"]).contains("a new run"), "{}", r["warnings"]);

    let r = run(&mut s, CMD, json!({"simulation": spinning(0.1, &[json!(0.1)]), "axes": [axis(1)], "supply": {"voltage": 12}}));
    let a = &r["axes"][0];
    assert_eq!(r["feasible"], json!(true), "{r}");
    assert!(r.get("first_infeasible").is_none() && a.get("samples").is_none(), "{r}");
    near(&a["peak_mechanical_power_w"]["value"], 10.0, 1e-8);
    near(&a["heat"]["peak_loss_w"], 2.0, 1e-8);
    // Over 0.1 s: 1 J of work, 0.2 J of heat, 1.2 J from the supply at 1 A.
    near(&a["energy"]["driving_work_j"], 1.0, 1e-9);
    near(&a["energy"]["copper_loss_j"], 0.2, 1e-9);
    near(&r["supply"]["drawn_j"], 1.2, 1e-9);
    near(&r["supply"]["peak_current_a"]["value"], 1.0, 1e-9);
}

/// The issue's second check: two axes at 4 A each on a 6 A supply. At 18 V and 100 rad/s the motor
/// is at full duty, so its current is the supply's. The two pulses together pass the limit, only
/// while both draw it; one after the other they don't.
#[test]
fn two_axes_overload_a_supply_only_while_both_pull() {
    let mut s = rotors("revolute", 2);
    let pulse = |start: f64| json!([[0, 0], [start, 0], [start + 0.001, 0.4], [start + 0.02, 0.4], [start + 0.021, 0]]);
    let check = |second: f64, supply: Value| json!({"simulation": spinning(0.1, &[pulse(0.02), pulse(second)]), "axes": [axis(1), axis(2)], "supply": supply, "include_samples": true});
    let limit = json!({"voltage": 18, "peak_current": 6});
    let r = run(&mut s, CMD, check(0.02, limit.clone()));
    near(&r["supply"]["peak_current_a"]["value"], 8.0, 1e-7);
    assert_eq!((&r["feasible"], &r["axes"][0]["feasible"], &r["axes"][1]["feasible"]), (&json!(false), &json!(true), &json!(true)));
    let first = &r["first_infeasible"];
    assert_eq!((&first["name"], &first["limit"], first.get("axis")), (&json!("supply"), &json!("peak_current"), None));
    // Inside the pulse and its ramps of 1 ms.
    assert!((0.02..0.021).contains(&num(&first["start_s"])) && (0.04..0.041).contains(&num(&first["end_s"])), "{first}");
    assert_eq!(r["supply"]["infeasible"].as_array().map(Vec::len), Some(1));

    let r = run(&mut s, CMD, check(0.06, limit));
    near(&r["supply"]["peak_current_a"]["value"], 4.0, 1e-7);
    assert_eq!((&r["feasible"], &r["supply"]["infeasible"]), (&json!(true), &json!([])));
    assert!(r.get("first_infeasible").is_none(), "{r}");

    // As a continuous limit the same 6 A is passed for a while, and kept over the cycle: some
    // 8 A for about a fifth of the time are some 3.6 A RMS.
    let r = run(&mut s, CMD, check(0.02, json!({"voltage": 18, "continuous_current": 6})));
    assert_eq!((&r["feasible"], &r["within_continuous"]), (&json!(true), &json!(true)));
    assert_eq!(r["supply"]["overloads"].as_array().map(Vec::len), Some(1));
    assert_eq!(r["supply"]["overloads"][0]["limit"], json!("continuous_current"));
    near(&r["supply"]["rms_current_a"], 8.0 * (0.2_f64).sqrt(), 0.05);
}

/// The rotor of #44183: 0.02 N·m for 0.1 s from rest turn it 53.4150409°, so the work is
/// 0.01864537 J, along the joint and, without loss, at the motor.
#[test]
fn a_motor_driven_runs_work_is_its_torque_times_its_angle() {
    let mut s = rotors("revolute", 1);
    let sim = json!({"duration": 0.1, "step": 0.0002, "output_interval": 0.001, "gravity": [0, 0, 0],
                     "forces": [{"type": "motor", "joint": "Axis 1", "effort": {"type": "constant", "value": 0.02}}]});
    let angle = 53.4150409_f64.to_radians();
    let r = run(&mut s, CMD, json!({"simulation": sim, "axes": [axis(1)], "supply": {"voltage": 12}}));
    let a = &r["axes"][0];
    assert_eq!(a["source"], json!("motor"));
    near(&a["energy"]["joint_work_j"], 0.02 * angle, 1e-9);
    near(&a["energy"]["driving_work_j"], 0.02 * angle, 1e-9);
    near(&a["energy"]["braking_work_j"], 0.0, 0.0);
    // From rest at a steady acceleration it ends at 2·angle/time.
    near(&a["peak_speed_rad_s"]["value"], 2.0 * angle / 0.1, 1e-6);
    near(&a["peak_speed_rad_s"]["time_s"], 0.1, 1e-12);
    // 0.2 A for 0.1 s in 2 Ω.
    near(&a["energy"]["copper_loss_j"], 0.008, 1e-12);

    // The run leaves a rotor of 100 kg·mm² out: 1e-4 kg·m² at 2·angle/time² take their torque on top.
    let extra = 1e-4 * 2.0 * angle / 0.01;
    let with = |included: bool| {
        let mut a = axis(1);
        a["motor"]["rotor_inertia"] = json!(100);
        a["load_includes_rotor_inertia"] = json!(included);
        json!({"simulation": sim, "axes": [a], "supply": {"voltage": 12}})
    };
    let r = run(&mut s, CMD, with(false));
    near(&r["axes"][0]["peak_torque_nm"]["value"], 0.02 + extra, 1e-7);
    near(&r["axes"][0]["energy"]["joint_work_j"], 0.02 * angle, 1e-9);
    let r = run(&mut s, CMD, with(true));
    near(&r["axes"][0]["peak_torque_nm"]["value"], 0.02, 1e-12);
}

/// Held still against 0.3 N·m a motor takes 3 A and turns 18 W into heat at no shaft power. Run one
/// second in four, the RMS current is half as large and the mean loss a quarter.
#[test]
fn a_stalled_motor_heats_and_a_rest_brings_it_within_its_continuous_current() {
    let mut s = rotors("revolute", 1);
    let sim = json!({"duration": 0.1, "gravity": [0, 0, 0],
                     "drives": [{"joint": "Axis 1", "profile": {"type": "constant", "value": 0}}],
                     "forces": [{"type": "motor", "joint": "Axis 1", "effort": {"type": "constant", "value": -0.3}}]});
    let mut a = axis(1);
    a["motor"]["name"] = json!("Lift");
    a["motor"]["occurrence"] = json!("Rotor 1");
    a["motor"]["continuous_current"] = json!(2);
    let mut p = json!({"simulation": sim, "axes": [a], "supply": {"voltage": 12}});
    let r = run(&mut s, CMD, p.clone());
    let a = &r["axes"][0];
    near(&a["energy"]["driving_work_j"], 0.0, 1e-12);
    near(&a["heat"]["average_loss_w"], 18.0, 1e-8);
    near(&a["rms_current_a"], 3.0, 1e-9);
    assert_eq!((&r["feasible"], &r["within_continuous"], &a["within_continuous"]), (&json!(true), &json!(false), &json!(false)));
    assert_eq!((&a["heat"]["motor"], a["heat"]["occurrence"].is_u64()), (&json!("Lift"), true));

    p["duty_period"] = json!(0.4);
    let r = run(&mut s, CMD, p);
    let a = &r["axes"][0];
    near(&a["rms_current_a"], 1.5, 1e-9);
    near(&a["heat"]["average_loss_w"], 4.5, 1e-8);
    near(&a["heat"]["peak_loss_w"], 18.0, 1e-8);
    near(&a["heat"]["energy_j"], 1.8, 1e-9);
    near(&a["heat"]["duty_period_s"], 0.4, 0.0);
    assert_eq!(r["within_continuous"], json!(true));
    // The overload itself is still told, apart from the continuous limit.
    assert_eq!(a["overloads"].as_array().map(Vec::len), Some(1));
    near(&a["overloads"][0]["required"], 3.0, 1e-9);
}

/// A shaft held back with 0.4 N·m at 100 rad/s gives 40 W; 32 W heat the winding and 8 W come back.
/// They go into a supply that takes them, else to the axis that needs them, else nowhere.
#[test]
fn braking_energy_goes_to_another_axis_or_a_supply_that_takes_it() {
    let mut s = rotors("revolute", 2);
    let one = |supply: Value| json!({"simulation": spinning(0.1, &[json!(-0.4), json!(0)]), "axes": [axis(1), axis(2)], "supply": supply});
    let r = run(&mut s, CMD, one(json!({"voltage": 24, "accepts_regeneration": true})));
    let e = &r["axes"][0]["energy"];
    near(&e["braking_work_j"], 4.0, 1e-8);
    near(&e["driving_work_j"], 0.0, 1e-12);
    near(&e["copper_loss_j"], 3.2, 1e-8);
    near(&e["returned_j"], 0.8, 1e-8);
    near(&r["supply"]["returned_j"], 0.8, 1e-8);
    near(&r["supply"]["peak_current_a"]["value"], -8.0 / 24.0, 1e-8);
    assert_eq!(r["supply"]["regeneration"], json!([]));

    let r = run(&mut s, CMD, one(json!({"voltage": 24, "accepts_regeneration": false})));
    near(&r["supply"]["rejected_j"], 0.8, 1e-8);
    near(&r["supply"]["returned_j"], 0.0, 0.0);
    near(&r["supply"]["peak_current_a"]["value"], 0.0, 0.0);
    assert_eq!(r["supply"]["regeneration"][0]["limit"], json!("regeneration"));
    assert!(text(&r["warnings"]).contains("braking resistor"), "{}", r["warnings"]);
    let r = run(&mut s, CMD, one(json!({"voltage": 24})));
    assert!(text(&r["unchecked"]).contains("supply.accepts_regeneration"), "{}", r["unchecked"]);

    // The other axis drives 0.1 N·m: it takes 12 W, 8 W of them from the brake.
    let mut p = one(json!({"voltage": 24, "accepts_regeneration": false}));
    p["simulation"] = spinning(0.1, &[json!(-0.4), json!(0.1)]);
    let r = run(&mut s, CMD, p);
    near(&r["supply"]["shared_j"], 0.8, 1e-8);
    near(&r["supply"]["drawn_j"], 0.4, 1e-8);
    near(&r["supply"]["rejected_j"], 0.0, 0.0);
}

/// An axis taking 12 W at 0 s and giving 8 W back at 1 s crosses zero at 12/20 = 0.6 s: 3.6 J are
/// drawn and 8 · 0.4 / 2 = 1.6 J come back, from 0.6 s on. Alone it shares nothing.
#[test]
fn power_that_changes_sign_between_two_instants_is_split_where_it_does() {
    use super::{State, Supply, supply_result};
    let axis = |powers: [f64; 2]| powers.map(|supply_power| State { supply_power, ..State::default() }).to_vec();
    let result = |accepts, axes: &[Vec<State>]| {
        let supply = Supply { voltage: 12.0, peak_current: Some(0.5), continuous_current: None, accepts };
        supply_result(&supply, &[0.0, 1.0], axes, 1.0, &mut super::Notes::default())
    };
    let is = |v: f64, want: f64| assert!((v - want).abs() < 1e-12, "{v} is not {want}");
    for accepts in [Some(false), None] {
        let r = result(accepts, &[axis([12.0, -8.0])]);
        is(r.drawn_j, 3.6);
        is(r.rejected_j, 1.6);
        is(r.returned_j, 0.0);
        is(r.shared_j, 0.0);
        let [back] = r.regeneration.as_slice() else { panic!("{:?}", r.regeneration) };
        is(back.start_s, 0.6);
        is(back.end_s, 1.0);
        is(back.required, 8.0);
        assert_eq!((back.first_sample, back.last_sample), (1, 1));
        // 1 A at 0 s falls to 0.5 A, 6 W, after 6/20 of the second.
        is(r.infeasible.first().map_or(f64::NAN, |i| i.end_s), 0.3);
    }
    let r = result(Some(true), &[axis([12.0, -8.0])]);
    is(r.returned_j, 1.6);
    is(r.rejected_j, 0.0);
    is(r.shared_j, 0.0);
    assert!(r.regeneration.is_empty(), "{:?}", r.regeneration);
    // A second axis that takes 8 W throughout uses all of it: 12 + 8 to 0 W, 10 J.
    let r = result(Some(false), &[axis([12.0, -8.0]), axis([8.0, 8.0])]);
    is(r.shared_j, 1.6);
    is(r.drawn_j, 10.0);
    is(r.rejected_j, 0.0);
    assert!(r.regeneration.is_empty(), "{:?}", r.regeneration);
}

/// Held back with 0.1 N·m at 200 rad/s from 12 V a motor needs 4 A to 16 A of braking current. With
/// a peak of 1 A there is none: the 1 A the torque takes would need 18 V.
#[test]
fn a_motor_with_no_current_within_its_limits_says_so() {
    let mut s = rotors("revolute", 1);
    let mut sim = spinning(0.01, &[json!(-0.1)]);
    sim["drives"][0]["profile"]["rate"] = json!(2.0 * HUNDRED);
    let mut a = axis(1);
    a["motor"]["peak_current"] = json!(1);
    let mut p = json!({"simulation": sim, "axes": [a], "supply": {"voltage": 12}, "include_samples": true});
    let r = run(&mut s, CMD, p.clone());
    assert_eq!(r["feasible"], json!(false));
    for sample in r["axes"][0]["samples"].as_array().unwrap() {
        near(&sample["current_a"], -1.0, 1e-8);
        near(&sample["voltage_v"], 18.0, 1e-7);
        assert_eq!((sample.get("available_current_a"), sample.get("available_torque_nm")), (Some(&Value::Null), Some(&Value::Null)));
    }
    assert!(text(&r["warnings"]).contains("between 0 s and 0.01 s it turns too fast"), "{}", r["warnings"]);

    let path = std::env::temp_dir().join(format!("solidcraft-motor-check-none-{}.csv", std::process::id()));
    p["output_path"] = json!(path.to_string_lossy());
    run(&mut s, CMD, p.clone());
    let file = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let columns: Vec<&str> = file.lines().next().unwrap().split(',').collect();
    let row: Vec<&str> = file.lines().nth(1).unwrap().split(',').collect();
    for name in ["available_current_a", "available_torque_nm"] {
        assert_eq!(row[columns.iter().position(|c| *c == name).unwrap()], "", "{file}");
    }

    // 5 A are enough of a peak to brake at that speed.
    p["axes"][0]["motor"]["peak_current"] = json!(5);
    p.as_object_mut().unwrap().remove("output_path");
    let r = run(&mut s, CMD, p);
    near(&r["axes"][0]["samples"][3]["available_current_a"], -5.0, 1e-9);
    assert!(!text(&r["warnings"]).contains("too fast"), "{}", r["warnings"]);
}

/// The file tells the motors and the supply apart by name, so names that are the same are refused:
/// two axes of one joint, two motors given one name, and a motor called `supply`.
#[test]
fn motors_are_named_apart_from_each_other_and_from_the_supply() {
    let mut s = rotors("cylindrical", 1);
    let drive = |index: usize| json!({"joint": "Axis 1", "index": index, "profile": {"type": "linear", "rate": 10}});
    let sim = json!({"duration": 0.01, "gravity": [0, 0, 0], "drives": [drive(0), drive(1)]});
    let on = |index: usize, name: Option<&str>| {
        let mut a = axis(1);
        a["index"] = json!(index);
        if let Some(name) = name {
            a["motor"]["name"] = json!(name);
        }
        a
    };
    let check = |axes: [Value; 2]| {
        let mut axes = axes;
        // The one of the two values that is a length has a lead.
        for a in &mut axes {
            if a["index"] == json!(1) {
                a["transmission"] = json!({"lead": 5});
            }
        }
        json!({"simulation": sim, "axes": axes, "supply": {"voltage": 12}})
    };
    let e = refused(&mut s, check([on(0, None), on(1, None)]));
    assert!(e.contains("`axes[0]` and `axes[1]` are both named `Axis 1`") && e.contains("motor.name"), "{e}");
    let e = refused(&mut s, check([on(0, Some("Lift")), on(1, Some("Lift"))]));
    assert!(e.contains("both named `Lift`"), "{e}");
    let e = refused(&mut s, check([on(0, Some("Turn")), on(1, Some("supply"))]));
    assert!(e.contains("`axes[1]`: a motor can't be named `supply`"), "{e}");
    let r = run(&mut s, CMD, check([on(0, Some("Turn")), on(1, None)]));
    assert_eq!((&r["axes"][0]["name"], &r["axes"][1]["name"]), (&json!("Turn"), &json!("Axis 1")));
}

/// Lifting the rotor's 0.0222912 kg at 10 mm/s by a screw of 5 mm a turn and 50 %: the force is its
/// weight, the shaft turns twice a second and takes `F · lead / 2π / 0.5`, and a converter of 80 %
/// draws a quarter more than the motor gets.
#[test]
fn a_length_is_driven_through_a_lead_with_its_losses() {
    let mut s = rotors("slider", 1);
    let sim = json!({"duration": 0.5, "drives": [{"joint": "Axis 1", "profile": {"type": "linear", "rate": 10}}]});
    let mut a = axis(1);
    a["transmission"] = json!({"lead": 5, "efficiency": 0.5, "reversed": true});
    a["converter"] = json!({"efficiency": 0.8, "max_duty": 0.5, "standing_loss": 0.25});
    let r = run(&mut s, CMD, json!({"simulation": sim, "axes": [a], "supply": {"voltage": 24}, "include_samples": true}));
    let a = &r["axes"][0];
    let weight = 0.0222912 * 9.80665;
    let torque = weight * 5e-3 / TAU / 0.5;
    let at = &a["samples"][10];
    near(&at["joint_effort"], weight, 1e-6);
    near(&at["joint_velocity"], 10.0, 1e-9);
    near(&at["speed_rad_s"], -2.0 * TAU, 1e-9);
    near(&at["torque_nm"], -torque, 1e-9);
    let current = torque / 0.1;
    let terminals = (2.0 * current + 0.1 * 2.0 * TAU) * current;
    near(&at["supply_power_w"], terminals / 0.8 + 0.25, 1e-7);
    near(&at["converter_loss_w"], terminals / 0.8 + 0.25 - terminals, 1e-7);
    near(&a["shaft"]["available_voltage_v"], 12.0, 0.0);
    near(&a["shaft"]["ratio"], -TAU / 5.0, 1e-12);
    assert_eq!(a["angle"], json!(false));
}

/// Everything a check lacks is named in one error, and what was only taken as ideal is said.
#[test]
fn missing_numbers_are_all_named() {
    let mut s = rotors("revolute", 1);
    let sim = spinning(0.01, &[json!(0.1)]);
    let e = refused(&mut s, json!({"simulation": sim, "axes": [{"joint": "Axis 1", "motor": {"resistance": 2, "rotor_inertia": 10}}], "supply": {}}));
    for name in ["supply.voltage", "axes[0].motor.torque_constant", "axes[0].motor.back_emf_constant", "axes[0].load_includes_rotor_inertia"] {
        assert!(e.contains(name), "{name}: {e}");
    }
    assert!(!e.contains("motor.resistance"), "{e}");

    let r = run(&mut s, CMD, json!({"simulation": sim, "axes": [axis(1)], "supply": {"voltage": 18}}));
    assert!(r.get("within_continuous").is_none(), "{r}");
    let unchecked = text(&r["unchecked"]);
    for name in ["axes[0].motor.peak_current", "axes[0].motor.continuous_current", "supply.peak_current", "supply.continuous_current"] {
        assert!(unchecked.contains(name), "{name}: {unchecked}");
    }
    let assumed = text(&r["assumptions"]);
    for part in ["direct drive", "rotor inertia", "converter"] {
        assert!(assumed.contains(part), "{part}: {assumed}");
    }

    // Kt in N·m/A beside a Ke in V per 1000 rpm.
    let mut a = axis(1);
    a["motor"]["back_emf_constant"] = json!(10.47);
    let r = run(&mut s, CMD, json!({"simulation": sim, "axes": [a], "supply": {"voltage": 18}}));
    assert!(text(&r["warnings"]).contains("Kt = 0.1"), "{}", r["warnings"]);
}

#[test]
fn what_a_check_cannot_use_is_refused_by_name() {
    let mut s = rotors("revolute", 2);
    let sim = spinning(0.01, &[json!(0.1)]);
    let base = json!({"simulation": sim, "axes": [axis(1)], "supply": {"voltage": 12}});
    let with = |path: &str, v: Value| {
        let mut p = base.clone();
        *p.pointer_mut(path).unwrap() = v;
        p
    };
    let axis_with = |key: &str, v: Value| {
        let mut a = axis(1);
        a[key] = v;
        with("/axes/0", a)
    };
    for (p, part) in [
        (with("/axes", json!([])), "`axes`"),
        (with("/axes", json!([axis(1), axis(1)])), "two axes"),
        (with("/axes/0/joint", json!("Axis 2")), "nothing drives"),
        (with("/axes/0/joint", json!("Nowhere")), "Nowhere"),
        (axis_with("index", json!(1)), "no value 1"),
        (axis_with("transmission", json!({"lead": 5})), "transmission.lead"),
        (axis_with("transmission", json!({"ratio": 0})), "transmission.ratio"),
        (axis_with("transmission", json!({"efficiency": 1.5})), "transmission.efficiency"),
        (axis_with("converter", json!({"max_duty": 0})), "converter.max_duty"),
        (axis_with("converter", json!({"standing_loss": -1})), "converter.standing_loss"),
        (with("/axes/0/motor/resistance", json!(0)), "motor.resistance"),
        (with("/axes/0/motor/torque_constant", json!(1e300)), "motor.torque_constant"),
        (with("/supply/voltage", json!(-12)), "supply.voltage"),
        (with("/simulation/duration", json!(-1)), "duration"),
    ] {
        let e = refused(&mut s, p);
        assert!(e.contains(part) && e.contains(CMD), "{part}: {e}");
    }
    for (key, v, part) in
        [("duty_period", json!(0.005), "duty_period"), ("format", json!("csv"), "`format`"), ("output_path", json!(" "), "`output_path`")]
    {
        let mut p = base.clone();
        p[key] = v;
        let e = refused(&mut s, p);
        assert!(e.contains(part), "{part}: {e}");
    }
    let mut p = base.clone();
    p["simulation"]["output_path"] = json!("run.json");
    assert!(refused(&mut s, p).contains("simulation.output_path"));
    // A drive no axis stands for is missing from the supply's load.
    let r = run(&mut s, CMD, json!({"simulation": spinning(0.01, &[json!(0.1), json!(0.1)]), "axes": [axis(1)], "supply": {"voltage": 12}}));
    assert!(text(&r["warnings"]).contains("`Axis 2`"), "{}", r["warnings"]);
}

/// The file holds every instant even when the reply doesn't: 21 per axis and for the supply.
#[test]
fn a_check_is_written_as_json_and_csv() {
    let mut s = rotors("revolute", 1);
    let dir = std::env::temp_dir();
    let mut a = axis(1);
    a["motor"]["name"] = json!("=Lift, left");
    let mut p = json!({"simulation": spinning(0.01, &[json!(0.4)]), "axes": [a], "supply": {"voltage": 18}});
    for ext in ["json", "csv"] {
        let path = dir.join(format!("solidcraft-motor-check-{}.{ext}", std::process::id()));
        p["output_path"] = json!(path.to_string_lossy());
        let r = run(&mut s, CMD, p.clone());
        assert!(r["axes"][0].get("samples").is_none() && r["output_path"].is_string(), "{r}");
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        if ext == "json" {
            let file: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(file["axes"][0]["samples"].as_array().map(Vec::len), Some(21));
            assert_eq!(file["supply"]["samples"].as_array().map(Vec::len), Some(21));
        } else {
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 1 + 21 + 21);
            let columns = lines[0].split(',').count();
            // A name with a comma is quoted, and no spreadsheet reads it as a formula.
            assert!(lines[1].starts_with("0,\"'=Lift, left\","), "{}", lines[1]);
            assert_eq!(lines[1].split(',').count(), columns + 1);
            let supply: Vec<&str> = lines[22].split(',').collect();
            assert_eq!((supply[1], supply.len()), ("supply", columns));
            // The columns stand under their names: 4 A, 18 V and 72 W.
            for (name, want) in [("current_a", 4.0), ("voltage_v", 18.0), ("supply_power_w", 72.0)] {
                let at = lines[0].split(',').position(|c| c == name).unwrap();
                assert!((supply[at].parse::<f64>().unwrap() - want).abs() < 1e-6, "{name}: {}", lines[22]);
            }
        }
    }
}
