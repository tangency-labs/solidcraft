//! `assembly.stability` against closed forms: a box chassis on its four bottom corners, the
//! same with a payload that moves the centre of mass, and inputs it must refuse.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use super::inspect;
use crate::Session;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

/// A chassis: one box 200 × 100 × 50 mm, its bottom on z = 0, centred at the origin.
fn chassis(s: &mut Session) {
    run(s, "solid.box", json!({"length": 200, "width": 100, "height": 50, "corner": [-100, -50, 0]}));
}

/// The chassis's four bottom corners.
const CORNERS: [&[f64; 3]; 4] = [&[-100.0, -50.0, 0.0], &[100.0, -50.0, 0.0], &[100.0, 50.0, 0.0], &[-100.0, 50.0, 0.0]];

fn contacts() -> Value {
    json!(CORNERS.iter().map(|p| json!({"point": p})).collect::<Vec<_>>())
}

#[test]
fn a_box_on_its_four_corners() {
    let mut s = crate::session();
    chassis(&mut s);
    let r = run(&mut s, "assembly.stability", json!({"contacts": contacts()}));
    // A uniform box's centre of mass is its centre; the margin is the half width (50, not the
    // half length 100), and the tilt about that edge is atan(50 / 25).
    assert!((num(&r["com"][0])).abs() < 1e-6 && num(&r["com"][1]).abs() < 1e-6 && (num(&r["com"][2]) - 25.0).abs() < 1e-6, "{}", r["com"]);
    assert!(num(&r["mass_kg"]) > 0.0);
    assert_eq!(r["stable"], json!(true));
    assert!((num(&r["margin_mm"]) - 50.0).abs() < 1e-6, "{}", r["margin_mm"]);
    let tip = r["tip"].as_object().expect("a tilt");
    assert!((num(&tip["angle_deg"]) - (50.0_f64 / 25.0).det_atan().to_degrees()).abs() < 1e-6, "{}", tip["angle_deg"]);
    // The hull is the four corners, counter-clockwise from the lowest.
    assert_eq!(r["polygon"], json!([[-100.0, -50.0], [100.0, -50.0], [100.0, 50.0], [-100.0, 50.0]]), "{}", r["polygon"]);
    assert!(r["samples"].is_null(), "{}", r["samples"]);
    assert!(r["warnings"].is_null(), "{}", r["warnings"]);
}

#[test]
fn a_payload_mass_outside_the_limits_is_named_as_out_of_range_not_as_not_positive() {
    let mut s = Session::default();
    chassis(&mut s);
    for kg in [0.0, -1.0, 1e12, 1e15] {
        let p = json!({"contacts": contacts(), "payload": {"mass_kg": kg, "point": [0, 0, 0]}});
        let e = s.execute("assembly.stability", &p).unwrap_err().to_string();
        if kg <= 0.0 {
            assert!(e.contains("`payload.mass_kg` must be a positive number of kg"), "{kg}: {e}");
        } else {
            assert!(e.contains("`payload.mass_kg` must be a number of kg above 0 and below 1e12"), "{kg}: {e}");
        }
    }
}

#[test]
fn a_payload_moves_the_centre_of_mass() {
    let mut s = crate::session();
    chassis(&mut s);
    // The chassis (from the reply of the plain check) and a payload of the same mass at
    // [0, 40, 40]: the centre of mass moves to [0, 20, 32.5], the margin to 30 and the tilt to
    // atan(30 / 32.5).
    let plain = run(&mut s, "assembly.stability", json!({"contacts": contacts()}));
    let kg = num(&plain["mass_kg"]);
    let r = run(&mut s, "assembly.stability", json!({"contacts": contacts(), "payload": {"mass_kg": kg, "point": [0, 40, 40]}}));
    assert!((num(&r["mass_kg"]) - 2.0 * kg).abs() < 1e-9, "{}", r["mass_kg"]);
    assert!((num(&r["com"][1]) - 20.0).abs() < 1e-6 && (num(&r["com"][2]) - 32.5).abs() < 1e-6, "{}", r["com"]);
    assert_eq!(r["stable"], json!(true));
    assert!((num(&r["margin_mm"]) - 30.0).abs() < 1e-6, "{}", r["margin_mm"]);
    let tip = r["tip"].as_object().expect("a tilt");
    assert!((num(&tip["angle_deg"]) - (30.0_f64 / 32.5).det_atan().to_degrees()).abs() < 1e-6, "{}", tip["angle_deg"]);
    // The edge it tips about is the near long side (y = 50).
    assert_eq!(tip["about"], json!([[100.0, 50.0], [-100.0, 50.0]]), "{}", tip["about"]);
}

#[test]
fn a_payload_past_the_edge_tips_it() {
    let mut s = crate::session();
    chassis(&mut s);
    let plain = run(&mut s, "assembly.stability", json!({"contacts": contacts()}));
    let kg = num(&plain["mass_kg"]);
    // Ten chassis masses at [0, 80, 40]: the centre of mass lands outside, at y = 800/11.
    let r = run(&mut s, "assembly.stability", json!({"contacts": contacts(), "payload": {"mass_kg": 10.0 * kg, "point": [0, 80, 40]}}));
    assert_eq!(r["stable"], json!(false));
    let want = -(800.0 / 11.0 - 50.0);
    assert!((num(&r["margin_mm"]) - want).abs() < 1e-6, "{} vs {want}", r["margin_mm"]);
    assert!(r.as_object().unwrap().get("tip").is_none(), "{}", r["tip"]);
}

#[test]
fn a_study_carries_the_centre_of_mass_over_the_polygon() {
    // A chassis 100 × 100 × 20 (its bottom on z = 0) with an arm 20 × 20 × 100 hinged at its
    // top centre about X, keyed from upright (0°) to horizontal (90°). The masses are as the
    // volumes (2 × 10⁵ : 4 × 10⁴, the density cancels): the centre of mass starts at
    // [0, 0, 20] with a margin of 50, and at 90° the arm carries it to |y| = 50·(4/24),
    // z = (2·10⁵·10 + 4·10⁴·20) / 2.4·10⁵, a margin of 50 − 50/6.
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Chassis", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 20, "corner": [-50, -50, 0]}));
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 100, "corner": [-10, -10, 20]}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Arm hinge",
               "a": {"occurrence": "Chassis", "point": [0, 0, 20], "z": [1, 0, 0]},
               "b": {"occurrence": "Arm", "point": [0, 0, 20], "z": [1, 0, 0]}}),
    );
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Arm hinge", "points": [[0, 0], [10, 90]]}]}));
    let contacts = json!([
        {"point": [-50.0, -50.0, 0.0]}, {"point": [50.0, -50.0, 0.0]},
        {"point": [50.0, 50.0, 0.0]}, {"point": [-50.0, 50.0, 0.0]},
    ]);
    let params = json!({"contacts": contacts, "study": "Swing"});
    let r = run(&mut s, "assembly.stability", params.clone());
    let original = s.doc.clone();
    let view = inspect(&s, &params, Some(10)).unwrap();
    assert!(view.frame.is_some() && !view.incomplete);
    assert!((view.report.margin_mm - num(&r["samples"][10]["margin_mm"])).abs() < 1e-6);
    assert!(inspect(&s, &params, Some(11)).is_err());
    assert!(std::sync::Arc::ptr_eq(&original, &s.doc));
    let samples = r["samples"].as_array().expect("a sample per step");
    assert_eq!(samples.len(), 11, "{}", r["samples"]);
    let first = &samples[0];
    assert!(
        (num(&first["com"][0])).abs() < 1e-6 && num(&first["com"][1]).abs() < 1e-6 && (num(&first["com"][2]) - 20.0).abs() < 1e-6,
        "{}",
        first["com"]
    );
    assert!((num(&first["margin_mm"]) - 50.0).abs() < 1e-6, "{}", first["margin_mm"]);
    assert_eq!(first["stable"], json!(true));
    // At 90° the arm lies along ±Y: the centre of mass has moved 50·(4/24) = 8⅓ sideways and
    // down to 11⅔, and the margin has shrunk by the same 8⅓.
    let last = samples.last().unwrap();
    assert!((num(&last["com"][0])).abs() < 1e-6, "{}", last["com"]);
    assert!((num(&last["com"][1]).abs() - 50.0 * 4.0 / 24.0).abs() < 1e-6, "{}", last["com"]);
    assert!((num(&last["com"][2]) - 35.0 / 3.0).abs() < 1e-6, "{}", last["com"]);
    assert!((num(&last["margin_mm"]) - (50.0 - 50.0 / 6.0)).abs() < 1e-6, "{}", last["margin_mm"]);
    assert_eq!(last["stable"], json!(true));
    assert_eq!(last["step"], json!(10.0));
    // The margin shrinks monotonically as the arm swings out.
    let margins: Vec<f64> = samples.iter().map(|smp| num(&smp["margin_mm"])).collect();
    assert!(margins.windows(2).all(|w| w[1] <= w[0] + 1e-9), "{margins:?}");
}

#[test]
fn two_contacts_stand_on_a_line() {
    let mut s = crate::session();
    chassis(&mut s);
    // Two contacts along one long side: the centre of mass at [0, 0] is 50 mm off their line,
    // and the answer says so — outside the support, at a margin of −50.
    let r = run(&mut s, "assembly.stability", json!({"contacts": [{"point": [-100.0, -50.0, 0.0]}, {"point": [100.0, -50.0, 0.0]}]}));
    assert_eq!(r["stable"], json!(false));
    assert!((num(&r["margin_mm"]) + 50.0).abs() < 1e-6, "{}", r["margin_mm"]);
    assert!(r.as_object().unwrap().get("tip").is_none(), "{}", r["tip"]);
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("stand on a line"))), "{:?}", r["warnings"]);
    // With the two contacts under the centre of mass it stands on the line itself, at zero
    // margin: any sideways tilt tips it.
    let r = run(&mut s, "assembly.stability", json!({"contacts": [{"point": [-100.0, 0.0, 0.0]}, {"point": [100.0, 0.0, 0.0]}]}));
    assert_eq!(r["stable"], json!(true));
    assert!(num(&r["margin_mm"]).abs() < 1e-6, "{}", r["margin_mm"]);
    assert!(r.as_object().unwrap().get("tip").is_none(), "{}", r["tip"]);
}

#[test]
fn hostile_parameters_are_refused() {
    let mut s = crate::session();
    chassis(&mut s);
    let one = json!({"point": [0, 0, 0]});
    let many: Vec<Value> = (0..17).map(|_| one.clone()).collect();
    for p in [
        json!({}),
        json!({"contacts": [one]}),
        json!({"contacts": many}),
        json!({"contacts": [one, one]}),
        json!({"contacts": [{"point": [0, 0, 0]}, {"occurrence": "No such part", "point": [0, 0, 0]}]}),
        json!({"contacts": contacts(), "payload": {"mass_kg": 0, "point": [0, 0, 0]}}),
        json!({"contacts": contacts(), "payload": {"mass_kg": -1, "point": [0, 0, 0]}}),
        json!({"contacts": contacts(), "payload": {"mass_kg": "heavy", "point": [0, 0, 0]}}),
        json!({"contacts": contacts(), "payload": {"mass_kg": 1}}),
        json!({"contacts": contacts(), "study": "No such study"}),
        json!({"contacts": contacts(), "samples": 2}),
        json!({"contacts": contacts(), "samples": 1001}),
    ] {
        assert!(s.execute("assembly.stability", &p).is_err(), "{p} should be refused");
    }
}

#[test]
fn inspection_keeps_the_crossed_edge_without_inventing_a_tilt() {
    let mut s = crate::session();
    chassis(&mut s);
    let plain = inspect(&s, &json!({"contacts": contacts()}), None).unwrap();
    let params = json!({"contacts": contacts(), "payload": {"mass_kg": plain.report.mass_kg, "point": [240, 0, 40]}});
    let view = inspect(&s, &params, None).unwrap();
    assert!(!view.incomplete && !view.report.stable && view.report.tip.is_none());
    assert!((view.report.margin_mm + 20.0).abs() < 1e-6);
    assert_eq!(view.edge, Some([[100.0, -50.0], [100.0, 50.0]]));
    let [x, y] = view.foot.unwrap();
    assert!((x - 100.0).abs() < 1e-6 && y.abs() < 1e-6);
}

#[test]
fn inspection_does_not_certify_a_line_or_assume_the_feet_are_level() {
    let mut s = crate::session();
    chassis(&mut s);
    let mut p = json!({"contacts": [{"point": [-100, 0, 0]}, {"point": [100, 0, 0]}]});
    let line = inspect(&s, &p, None).unwrap();
    assert!(line.incomplete && line.report.tip.is_none());
    p["contacts"] = contacts();
    p["contacts"][2]["point"][2] = json!(4);
    let uneven = inspect(&s, &p, None).unwrap();
    assert!(uneven.incomplete && (uneven.ground - 1.0).abs() < 1e-6);
    assert!(!uneven.report.warnings.is_empty());
}
