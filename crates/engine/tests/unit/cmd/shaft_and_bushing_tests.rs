//! Hand-worked cases, sources, refusals and hostile input of `inspect.shaft_and_bushing` (#36659).

use serde_json::Value;
use solidcraft_derive::json;
use std::f64::consts::PI;

use crate::Session;

const CMD: &str = "inspect.shaft_and_bushing";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn shaft(s: &mut Session, p: Value) -> Value {
    run(s, CMD, json!({"shaft": p}))
}

fn bushing(s: &mut Session, p: Value) -> Value {
    run(s, CMD, json!({"bushing": p}))
}

fn bearing(s: &mut Session, p: Value) -> Value {
    run(s, CMD, json!({"bearings": [p]}))
}

fn refusal(s: &mut Session, p: Value) -> String {
    s.execute(CMD, &p).map_or_else(|e| e.to_string(), |r| panic!("accepted {p}: {r}"))
}

#[track_caller]
fn close(got: &Value, want: f64) {
    let got = got.as_f64().unwrap_or_else(|| panic!("{got} is no number"));
    assert!((got - want).abs() <= 1e-9 * want.abs().max(1.0), "{got} is not {want}");
}

/// Why result `what` is not there, or question `what` is open.
fn why(reply: &Value, list: &str, what: &str) -> String {
    let row = reply[list].as_array().unwrap().iter().find(|r| r["what"] == what);
    row.unwrap_or_else(|| panic!("no {what} in {}", reply[list]))["why"].as_str().unwrap().to_string()
}

fn check<'a>(reply: &'a Value, result: &str) -> &'a Value {
    reply["checks"].as_array().unwrap().iter().find(|c| c["result"] == result).unwrap()
}

fn input<'a>(reply: &'a Value, input: &str) -> &'a Value {
    reply["inputs"].as_array().unwrap().iter().find(|c| c["input"] == input).unwrap_or_else(|| panic!("no {input} in {}", reply["inputs"]))
}

/// The issue's case: 1000 N in the middle of a 200 mm span gives 500 N on each support and
/// 1000 N · 200 mm / 4 = 50 N·m, before there is any diameter. Reversed, all of it reverses.
#[test]
fn a_central_load_gives_the_issues_reactions_and_moment() {
    let mut s = crate::session();
    for (force, sign) in [(json!(1000), 1.0), (json!("-1 kN"), -1.0)] {
        let r = shaft(&mut s, json!({"supports": [0, 200], "load": {"at": 100, "force": force}}));
        assert_eq!(r["shaft"]["reactions"], json!([{"at_mm": 0.0, "force_n": 500.0 * sign}, {"at_mm": 200.0, "force_n": 500.0 * sign}]));
        assert_eq!((&r["shaft"]["max_bending_moment_nm"], &r["shaft"]["max_bending_at_mm"]), (&json!(50.0 * sign), &json!(100.0)));
        // Without a diameter there is no stress, and nothing is said to hold.
        assert_eq!((&r["shaft"]["bending_stress_mpa"], &r["shaft"]["equivalent_stress_mpa"]), (&Value::Null, &Value::Null));
        assert_eq!(why(&r, "not_calculated", "shaft.bending_stress_mpa"), "not given: `diameter`");
        assert_eq!(why(&r, "not_calculated", "shaft.torsion_stress_mpa"), "not given: `diameter`, `torque` (0 when the shaft carries none)");
        assert_eq!(r["status"], "not_checked");
    }
}

/// By hand, supports at 0 and 200 mm and 1000 N: at 50 mm 750/250 N and 750 N · 50 mm; 50 mm
/// beyond the second −250/1250 N and −1000 N · 50 mm there; on a support nothing bends.
#[test]
fn a_load_off_the_middle_beyond_a_support_and_on_one() {
    let mut s = crate::session();
    let mut at = |supports: Value, at: f64| {
        let r = shaft(&mut s, json!({"supports": supports, "load": {"at": at, "force": 1000}}));
        let r = r["shaft"].clone();
        (
            r["reactions"][0]["force_n"].clone(),
            r["reactions"][1]["force_n"].clone(),
            r["max_bending_moment_nm"].clone(),
            r["max_bending_at_mm"].clone(),
        )
    };
    assert_eq!(at(json!([0, 200]), 50.0), (json!(750.0), json!(250.0), json!(37.5), json!(50.0)));
    assert_eq!(at(json!([0, 200]), 250.0), (json!(-250.0), json!(1250.0), json!(-50.0), json!(200.0)));
    assert_eq!(at(json!([0, 200]), -50.0), (json!(1250.0), json!(-250.0), json!(-50.0), json!(0.0)));
    assert_eq!(at(json!([0, 200]), 0.0), (json!(1000.0), json!(0.0), json!(0.0), Value::Null));
    // The supports the other way round, from another zero: the reactions keep their order.
    assert_eq!(at(json!([330, 130]), 180.0), (json!(250.0), json!(750.0), json!(37.5), json!(180.0)));
}

#[test]
fn two_supports_at_one_place_are_refused_by_name() {
    let mut s = crate::session();
    let same = json!({"shaft": {"supports": ["4 cm", 40], "load": {"at": 100, "force": 1000}}});
    let e = refusal(&mut s, same);
    assert!(e.contains("`shaft.supports`: both are at 40 mm; the shaft needs two that lie apart"), "{e}");
}

/// By hand: a 20 mm shaft has π·20³/32 = 250π mm³, so 50 N·m bends it with 200/π MPa and as much
/// torque turns it with 100/π MPa; von Mises gives (100/π)·√7, Tresca (100/π)·√8. A 10 mm bore
/// takes a sixteenth of the section away.
#[test]
fn stresses_of_a_solid_and_a_hollow_shaft_by_both_hypotheses() {
    let mut s = crate::session();
    let base = json!({"diameter": 20, "supports": [0, 200], "load": {"at": 100, "force": 1000}, "torque": "-50000 N mm"});
    let with = |key: &str, v: Value| {
        let mut p = base.clone();
        p[key] = v;
        p
    };
    let r = shaft(&mut s, base.clone());
    close(&r["shaft"]["second_moment_mm4"], 2500.0 * PI);
    close(&r["shaft"]["bending_stress_mpa"], 200.0 / PI);
    close(&r["shaft"]["torsion_stress_mpa"], 100.0 / PI);
    close(&r["shaft"]["equivalent_stress_mpa"], 100.0 / PI * 7.0_f64.sqrt());
    assert_eq!(r["shaft"]["hypothesis"], "distortion_energy");
    let r = shaft(&mut s, with("hypothesis", json!("maximum_shear")));
    close(&r["shaft"]["equivalent_stress_mpa"], 100.0 / PI * 8.0_f64.sqrt());
    assert_eq!(r["shaft"]["hypothesis"], "maximum_shear");
    let r = shaft(&mut s, with("bore", json!("1 cm")));
    close(&r["shaft"]["bending_stress_mpa"], 200.0 / PI * 16.0 / 15.0);
    close(&r["shaft"]["torsion_stress_mpa"], 100.0 / PI * 16.0 / 15.0);
    let e = refusal(&mut s, json!({"shaft": with("bore", json!(20))}));
    assert!(e.contains("`shaft.bore`: 20 mm is not smaller than the diameter of 20 mm"), "{e}");
}

/// A torque or a load that is not given is asked for, not taken as 0; given as 0 it counts.
#[test]
fn a_missing_torque_or_load_is_named_and_a_zero_counts() {
    let mut s = crate::session();
    let bent = json!({"diameter": 20, "supports": [0, 200], "load": {"at": 100, "force": 1000}, "allowable_stress": 100});
    let r = shaft(&mut s, bent.clone());
    assert_eq!(why(&r, "not_calculated", "shaft.equivalent_stress_mpa"), "not given: the torsion stress");
    assert_eq!((&r["status"], &check(&r, "shaft.equivalent_stress_mpa")["status"]), (&json!("not_checked"), &json!("not_checked")));
    let mut with = bent;
    with["torque"] = json!(0);
    let r = shaft(&mut s, with);
    close(&r["shaft"]["equivalent_stress_mpa"], 200.0 / PI);
    assert_eq!(r["status"], "within_allowable");
    let r = shaft(&mut s, json!({"diameter": 20, "load": {"at": 0, "force": 0}, "torque": 50}));
    close(&r["shaft"]["equivalent_stress_mpa"], 100.0 / PI * 3.0_f64.sqrt());
    assert_eq!(why(&r, "not_calculated", "shaft.reactions"), "not given: `supports`");
    let r = shaft(&mut s, json!({"diameter": 20, "torque": 50}));
    assert!(why(&r, "not_calculated", "shaft.max_bending_moment_nm").contains("`load`"));
    assert_eq!(r["shaft"]["equivalent_stress_mpa"], Value::Null);
}

/// By hand: 1000 N on 20 × 25 mm is 2 MPa; 20 mm at 3000 turns a minute slides at π m/s; 18
/// million turns take 100 h of them.
#[test]
fn a_bushings_pressure_speed_and_hours() {
    let mut s = crate::session();
    let r = bushing(&mut s, json!({"force": -1000, "diameter": 20, "length": 25, "speed": 3000, "revolutions": 18e6}));
    assert_eq!((&r["bushing"]["pressure_mpa"], &r["bushing"]["projected_area_mm2"]), (&json!(2.0), &json!(500.0)));
    close(&r["bushing"]["sliding_speed_m_s"], PI);
    close(&r["bushing"]["running_hours"], 100.0);
    assert_eq!(r["not_calculated"], json!([]));
    let r = bushing(&mut s, json!({"diameter": 20, "speed": "-50 rev/s"}));
    close(&r["bushing"]["sliding_speed_m_s"], PI);
    assert_eq!(why(&r, "not_calculated", "bushing.pressure_mpa"), "not given: `force`, `length`");
}

#[test]
fn a_standstill_gives_no_hours_and_says_why() {
    let mut s = crate::session();
    let r = bushing(&mut s, json!({"force": 1000, "diameter": 20, "length": 25, "speed": 0, "revolutions": 18e6}));
    assert_eq!((&r["bushing"]["running_hours"], &r["bushing"]["sliding_speed_m_s"]), (&Value::Null, &json!(0.0)));
    assert!(why(&r, "not_calculated", "bushing.running_hours").contains("standstill"));
    let r = bushing(&mut s, json!({"revolutions": 18e6}));
    assert_eq!(why(&r, "not_calculated", "bushing.running_hours"), "not given: `speed`");
    // A number of turns nobody gave is missed like any other value.
    let r = bushing(&mut s, json!({"force": 1000, "diameter": 20, "length": 25, "speed": 3000}));
    assert_eq!(r["not_calculated"], json!([{"what": "bushing.running_hours", "why": "not given: `revolutions`"}]));
    let r = bushing(&mut s, json!({"revolutions": 1e15, "speed": 1e-310}));
    assert_eq!(r["bushing"]["running_hours"], Value::Null);
}

#[test]
fn only_a_given_allowable_value_is_judged() {
    let mut s = crate::session();
    let mut p = json!({"force": 1000, "diameter": 20, "length": 25, "speed": 3000});
    let r = bushing(&mut s, p.clone());
    let pressure = check(&r, "bushing.pressure_mpa");
    assert_eq!((&pressure["status"], &pressure["value"], &pressure["allowable"]), (&json!("not_checked"), &json!(2.0), &Value::Null));
    assert_eq!(pressure["why"], "`bushing.allowable_pressure` is not given");
    // As much as allowed is within it; in another unit too.
    for (allowable, status) in [(json!(2), "within_allowable"), (json!("2000 kPa"), "within_allowable"), (json!(1.999), "over_allowable")] {
        p["allowable_pressure"] = allowable;
        let r = bushing(&mut s, p.clone());
        assert_eq!(check(&r, "bushing.pressure_mpa")["status"], status);
        // One value over is enough; one within says nothing about the other.
        assert_eq!(r["status"], if status == "over_allowable" { status } else { "not_checked" });
    }
    p["allowable_pressure"] = json!("1 ksi");
    p["allowable_speed"] = json!("200 m/min");
    let r = bushing(&mut s, p);
    assert_eq!(r["status"], "within_allowable");
    close(&check(&r, "bushing.pressure_mpa")["allowable"], 6.894_757_293_168_361);
}

#[test]
fn what_is_not_looked_at_is_always_listed() {
    let mut s = crate::session();
    for p in [json!({"shaft": {}}), json!({"bushing": {}}), json!({"shaft": {}, "bushing": {}})] {
        let r = run(&mut s, CMD, p);
        for what in ["notch_effect", "fatigue", "deflection", "lubrication", "life"] {
            assert!(!why(&r, "not_checked", what).is_empty());
        }
        assert_eq!(r["status"], "not_checked");
    }
}

/// A 20 mm pin 25 mm long in body `Pin`, both as parameters, and a plate with a hole of `d`.
fn pin_and_plate(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "d", "expression": "20 mm"}));
    run(s, "parameters.add", json!({"name": "l", "expression": "25 mm"}));
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": "d / 2", "height": "l", "body_name": "Pin"}));
    run(s, "solid.box", json!({"length": 60, "width": 60, "height": 12, "corner": [100, 0, 0], "body_name": "Plate"}));
    run(
        s,
        "solid.cylinder",
        json!({"base": [130, 30, -1], "axis": [0, 0, 1], "radius": "d / 2", "height": 14, "operation": "cut", "bodies": ["Plate"]}),
    );
}

/// The round face of `body`: its index and name.
fn round(s: &mut Session, body: &str) -> (Value, Value) {
    let faces = run(s, "model.faces", json!({"body": body}))["faces"].clone();
    let face = faces.as_array().unwrap().iter().find(|f| f["surface_type"] == "cylinder").unwrap().clone();
    (face["index"].clone(), face["name"].clone())
}

/// Diameter and length are read off the chosen face and named as measured; when the model
/// changes, the same call gives the new values and calls the earlier result outdated.
#[test]
fn sizes_measured_on_the_model_follow_it_and_outdate_the_result() {
    let mut s = crate::session();
    pin_and_plate(&mut s);
    let (index, name) = round(&mut s, "Pin");
    let pick = json!({"body": "Pin", "face": name});
    let mut p = json!({"bushing": {"force": 1000, "diameter": pick, "length": {"body": "Pin", "face": index}}});
    let r = run(&mut s, CMD, p.clone());
    close(&r["bushing"]["pressure_mpa"], 2.0);
    let diameter = input(&r, "bushing.diameter");
    assert_eq!((&diameter["source"], &diameter["unit"]), (&json!("measured"), &json!("mm")));
    assert_eq!(diameter["measured_on"], json!({"body": "Pin", "face": index, "name": name, "internal": false}));
    close(&diameter["value"], 20.0);
    close(&input(&r, "bushing.length")["value"], 25.0);
    assert_eq!((&input(&r, "bushing.force")["source"], &r["outdated"], &r["warnings"]), (&json!("typed"), &Value::Null, &Value::Null));

    p["previous"] = r["basis"].clone();
    assert_eq!(run(&mut s, CMD, p.clone())["outdated"], false);
    // Moving the part changes nothing it is worked out from.
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "translate": [3.3, 7.7, 11.1]}));
    assert_eq!(run(&mut s, CMD, p.clone())["outdated"], false);
    run(&mut s, "parameters.change", json!({"name": "l", "expression": "40 mm"}));
    let longer = run(&mut s, CMD, p.clone());
    assert_eq!((&longer["outdated"], longer["basis"] == r["basis"]), (&json!(true), false));
    close(&longer["bushing"]["pressure_mpa"], 1.25);
    // The values typed in instead give the same basis: only values count.
    let typed = json!({"bushing": {"force": "1 kN", "diameter": "d", "length": "l"}, "previous": longer["basis"]});
    let typed = run(&mut s, CMD, typed);
    assert_eq!((&typed["outdated"], &input(&typed, "bushing.length")["given"]), (&json!(false), &json!("l")));
    assert_eq!(input(&typed, "bushing.length")["source"], "typed");
}

/// Far from zero the span is in the last digits of the places: half of 1000 N on each support, and
/// three quarters on the first once the second is twice as far away.
#[test]
fn a_small_move_of_a_support_far_from_zero_outdates_the_result() {
    let mut s = crate::session();
    let mut p = json!({"shaft": {"supports": [1e8, 100_000_000.01], "load": {"at": 100_000_000.005, "force": 1000}}});
    let first = run(&mut s, CMD, p.clone());
    p["previous"] = first["basis"].clone();
    assert_eq!(run(&mut s, CMD, p.clone())["outdated"], false);
    p["shaft"]["supports"][1] = json!(100_000_000.02);
    let r = run(&mut s, CMD, p);
    for (r, share) in [(&first, 500.0), (&r, 750.0)] {
        let on_first = r["shaft"]["reactions"][0]["force_n"].as_f64().unwrap();
        assert!((on_first - share).abs() < 0.01, "{on_first} is not {share}");
    }
    assert_eq!(r["outdated"], true);
}

#[test]
fn a_shaft_is_measured_outside_and_its_bore_inside() {
    let mut s = crate::session();
    pin_and_plate(&mut s);
    let pin = json!({"body": "Pin", "face": round(&mut s, "Pin").0});
    let hole = json!({"body": "Plate", "face": round(&mut s, "Plate").0});
    let r = shaft(&mut s, json!({"diameter": pin, "torque": 50, "supports": [0, 200], "load": {"at": 100, "force": 0}}));
    close(&r["shaft"]["torsion_stress_mpa"], 100.0 / PI);
    let e = refusal(&mut s, json!({"shaft": {"diameter": hole}}));
    assert!(e.contains("`shaft.diameter`") && e.contains("`Plate`") && e.contains("wall of a hole"), "{e}");
    let e = refusal(&mut s, json!({"shaft": {"diameter": 40, "bore": pin}}));
    assert!(e.contains("`shaft.bore`") && e.contains("outside face"), "{e}");
    let r = shaft(&mut s, json!({"diameter": 40, "bore": hole}));
    close(&r["shaft"]["second_moment_mm4"], PI * (40.0 * 40.0 * 40.0 * 40.0 - 20.0 * 20.0 * 20.0 * 20.0) / 64.0);
    // A bushing runs on either.
    let r = bushing(&mut s, json!({"diameter": hole, "length": hole, "force": 480}));
    close(&r["bushing"]["pressure_mpa"], 2.0);
    assert_eq!(input(&r, "bushing.length")["measured_on"]["internal"], true);
}

#[test]
fn a_face_that_is_gone_flat_or_a_mesh_is_refused_by_name() {
    let mut s = crate::session();
    pin_and_plate(&mut s);
    let (_, name) = round(&mut s, "Plate");
    let faces = run(&mut s, "model.faces", json!({"body": "Pin"}))["faces"].clone();
    let flat = faces.as_array().unwrap().iter().find(|f| f["surface_type"] == "plane").unwrap()["index"].clone();
    let on = |body: &str, face: Value| json!({"bushing": {"length": {"body": body, "face": face}}});
    let hole = on("Plate", name.clone());
    run(&mut s, CMD, hole.clone());
    let cut = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": cut}));
    let mut says = |p: Value, part: &str| {
        let e = refusal(&mut s, p);
        assert!(e.contains("`bushing.length`") && e.contains(part), "{e}");
    };
    says(hole, &format!("has no face named `{}`", name.as_str().unwrap()));
    says(on("Pin", flat), "is no cylinder that can be measured exactly");
    says(on("Pin", json!(99)), "there is no face 99");
    says(on("pin", json!(0)), "did you mean `Pin`?");
    let file = std::env::temp_dir().join(format!("solidcraft-shaft-{}.stl", std::process::id()));
    run(&mut s, "file.save_mesh", json!({"path": file, "bodies": ["Pin"]}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": file}));
    std::fs::remove_file(&file).unwrap();
    let mesh = s.world_state().unwrap().bodies[0].name.clone();
    let e = refusal(&mut s, on(&mesh, json!(0)));
    assert!(e.contains("is a mesh"), "{e}");
}

/// Half a pin still has its diameter and length; that the other half is missing is said.
#[test]
fn a_face_that_is_not_the_whole_cylinder_is_pointed_out() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 25, "body_name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 27, "corner": [-20, 0, -1], "operation": "cut", "bodies": ["Pin"]}));
    let pick = json!({"body": "Pin", "face": round(&mut s, "Pin").0});
    let r = bushing(&mut s, json!({"force": 1000, "diameter": pick, "length": pick}));
    close(&r["bushing"]["pressure_mpa"], 2.0);
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.len() == 1 && warnings[0].as_str().unwrap().contains("covers 50.0 % of the whole cylinder"), "{r}");
}

/// A bare number is in the design's unit, a unit written out is itself.
#[test]
fn lengths_are_read_in_the_designs_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    let r = shaft(&mut s, json!({"supports": [0, 10], "load": {"at": "127 mm", "force": "100 lbf"}}));
    assert_eq!(r["shaft"]["reactions"][1]["at_mm"], 254.0);
    close(&r["shaft"]["max_bending_moment_nm"], 100.0 * 4.448_221_615_260_5 * 0.254 / 4.0);
    assert_eq!((&input(&r, "shaft.load.force")["given"], &input(&r, "shaft.load.force")["unit"]), (&json!("100 lbf"), &json!("N")));
}

#[test]
fn hostile_values_are_refused_and_the_design_stays_as_it_is() {
    let mut s = crate::session();
    pin_and_plate(&mut s);
    let revision = s.doc_revision();
    for bad in [
        json!({}),
        json!({"shaft": null}),
        json!({"shaft": 5}),
        json!({"shaft": {"diameter": 0}}),
        json!({"shaft": {"diameter": -20}}),
        json!({"shaft": {"diameter": "0/0"}}),
        json!({"shaft": {"diameter": "1e308 * 10"}}),
        json!({"shaft": {"diameter": "nothing"}}),
        json!({"shaft": {"diameter": "30 deg"}}),
        json!({"shaft": {"diameter": 20, "bore": -1}}),
        json!({"shaft": {"diameter": {"body": "Pin"}}}),
        json!({"shaft": {"diameter": {"body": "Pin", "face": -1}}}),
        json!({"shaft": {"diameter": {"body": "Pin", "face": 0, "edge": 1}}}),
        json!({"shaft": {"supports": [0]}}),
        json!({"shaft": {"supports": [0, 100, 200]}}),
        json!({"shaft": {"load": {"force": 5}}}),
        json!({"shaft": {"torque": "5 N"}}),
        json!({"shaft": {"torque": "inf"}}),
        json!({"shaft": {"torque": "nan N m"}}),
        json!({"shaft": {"torque": 1e13}}),
        json!({"shaft": {"torque": "N m"}}),
        json!({"shaft": {"torque": true}}),
        json!({"shaft": {"torque": "9".repeat(5000)}}),
        json!({"shaft": {"allowable_stress": 0}}),
        json!({"shaft": {"allowable_stress": -5}}),
        json!({"shaft": {"hypothesis": "guess"}}),
        json!({"bushing": {"speed": "3000 N"}}),
        json!({"bushing": {"revolutions": -1}}),
        json!({"bushing": {"revolutions": 1e300}}),
        json!({"bushing": {"length": 1e300}}),
        json!({"bushing": {"force": 1e12, "diameter": 1e-300, "length": 1e-300}}),
        json!({"shaft": {}, "previous": "x".repeat(300)}),
        json!({"shaft": {"load": []}}),
        json!({"shaft": {"load": [{"at": 0}]}}),
        json!({"shaft": {"load": {"at": 0, "moment": "5 N"}}}),
        json!({"shaft": {"load": vec![json!({"at": 0, "force": 1}); 101]}}),
        json!({"shaft": {"supports": [0, 200], "load": [{"at": 1, "force": 1e12}, {"at": 1e300, "force": 1}]}}),
        json!({"shaft": {"sections": []}}),
        json!({"shaft": {"sections": [{"length": 10}]}}),
        json!({"shaft": {"sections": [{"length": 0, "diameter": 20}]}}),
        json!({"shaft": {"sections": [{"length": 10, "diameter": 20, "bore": 20}]}}),
        json!({"shaft": {"sections": vec![json!({"length": 1, "diameter": 20}); 101]}}),
        json!({"shaft": {"axial_support": "third"}}),
        json!({"shaft": {"elastic_modulus": 0}}),
        json!({"shaft": {"allowable_deflection": 0}}),
        json!({"shaft": {"allowable_tilt": "5 mm"}}),
        json!({"bushing": {"clearance": {"bore": 0}}}),
        json!({"bushing": {"clearance": {"shaft_expansion": 12}}}),
        json!({"bushing": {"clearance": {"bushing_rise": "20 MPa"}}}),
        json!({"bushing": {"clearance": {"bore": 20, "shaft": 20, "bushing_expansion": 1e-2, "bushing_rise": -1000, "shaft_rise": 0}}}),
        json!({"bushing": {"film": {"viscosity": 0}}}),
        json!({"bearings": []}),
        json!({"bearings": vec![json!({}); 17]}),
        json!({"bearings": [{"kind": "magnetic"}]}),
        json!({"bearings": [{"rating": 0}]}),
        json!({"bearings": [{"x": -1}]}),
        json!({"bearings": [{"reliability_factor": 1.5}]}),
        json!({"bearings": [{"condition_factor": 0}]}),
        json!({"bearings": [{"required_hours": -5}]}),
        json!({"bearings": [{"kind": "ball", "rating": 1e12, "equivalent_load": 1e-300}]}),
    ] {
        refusal(&mut s, bad);
    }
    let r = shaft(&mut s, json!({"diameter": 20, "bore": 0, "supports": [-9e8, 9e8], "load": {"at": 0, "force": "1e6 kN"}, "torque": 0}));
    assert!(r["shaft"]["equivalent_stress_mpa"].as_f64().unwrap().is_finite());
    assert_eq!(s.doc_revision(), revision);
}

/// By hand, supports 200 mm apart with 600 N at 50 mm and 1000 N at 150 mm: moments about the first
/// give (600·50 + 1000·150)/200 = 900 N on the second, so 700 N on the first, and 900 N · 50 mm =
/// 45 N·m at 150 mm. A moment of 40 N·m alone pushes both with 40 000/200 = 200 N, one each way.
#[test]
fn several_loads_and_a_moment_add_up() {
    let mut s = crate::session();
    let r = shaft(&mut s, json!({"supports": [0, 200], "load": [{"at": 50, "force": 600}, {"at": "15 cm", "force": "1 kN"}]}));
    assert_eq!(r["shaft"]["reactions"], json!([{"at_mm": 0.0, "force_n": 700.0}, {"at_mm": 200.0, "force_n": 900.0}]));
    assert_eq!((&r["shaft"]["max_bending_moment_nm"], &r["shaft"]["max_bending_at_mm"]), (&json!(45.0), &json!(150.0)));
    assert_eq!((&input(&r, "shaft.load[1].force")["value"], &input(&r, "shaft.load[1].at")["value"]), (&json!(1000.0), &json!(150.0)));
    let r = shaft(&mut s, json!({"supports": [0, 200], "load": {"at": 50, "moment": "40000 N mm"}}));
    assert_eq!(r["shaft"]["reactions"], json!([{"at_mm": 0.0, "force_n": -200.0}, {"at_mm": 200.0, "force_n": 200.0}]));
    assert_eq!((&r["shaft"]["max_bending_moment_nm"], &r["shaft"]["max_bending_at_mm"]), (&json!(30.0), &json!(50.0)));
}

/// By hand: a 20 mm shaft has 100π mm², so 10 kN along it are 100/π MPa beside the 200/π MPa of
/// 1000 N in the middle, 300/π together. The support that holds it takes all of it.
#[test]
fn a_force_along_the_shaft_needs_a_support_that_holds_it() {
    let mut s = crate::session();
    let mut p = json!({"diameter": 20, "supports": [0, 200], "load": {"at": 100, "force": 1000, "axial": "10 kN"}, "torque": 0});
    let r = shaft(&mut s, p.clone());
    assert!(why(&r, "not_calculated", "shaft.axial_stress_mpa").contains("`axial_support`"));
    assert_eq!(why(&r, "not_calculated", "shaft.equivalent_stress_mpa"), "not given: the axial stress");
    close(&r["shaft"]["bending_stress_mpa"], 200.0 / PI);
    let mut bases = vec![r["basis"].clone()];
    for (support, axial, on) in [("first", 1e4, [-1e4, 0.0]), ("second", -1e4, [0.0, 1e4]), ("first", -1e4, [1e4, 0.0])] {
        p["axial_support"] = json!(support);
        p["load"]["axial"] = json!(axial);
        let r = shaft(&mut s, p.clone());
        close(&r["shaft"]["axial_stress_mpa"], 100.0 / PI);
        close(&r["shaft"]["equivalent_stress_mpa"], 300.0 / PI);
        assert_eq!(r["shaft"]["critical_at_mm"], 100.0);
        for (reaction, held) in r["shaft"]["reactions"].as_array().unwrap().iter().zip(on) {
            assert_eq!((&reaction["force_n"], &reaction["axial_n"]), (&json!(500.0), &json!(held)));
        }
        // Pushed towards the support that holds it, it can buckle; pulled away from it, it can't.
        let pushed = r["not_checked"].as_array().unwrap().iter().any(|row| row["what"] == "buckling");
        assert_eq!(pushed, (support == "first") == (axial < 0.0), "{support} {axial}");
        bases.push(r["basis"].clone());
    }
    bases.sort_by_key(Value::to_string);
    bases.dedup();
    assert_eq!(bases.len(), 4, "each choice of the support is another basis");
}

/// By hand, 1000 N in the middle of 200 mm of 20 mm steel (E 210 GPa, I = 2500π mm⁴): the middle
/// goes `F·l³/(48·E·I)` = 0.10105 mm out, and the ends lean `F·l²/(16·E·I)` = 1.5157 mrad.
#[test]
fn a_shaft_bends_out_and_leans_in_its_supports() {
    let mut s = crate::session();
    let mut p = json!({"diameter": 20, "supports": [0, 200], "load": {"at": 100, "force": 1000}});
    let r = shaft(&mut s, p.clone());
    assert_eq!(why(&r, "not_calculated", "shaft.max_deflection_mm"), "not given: `elastic_modulus`");
    assert!(!why(&r, "not_checked", "deflection").is_empty());
    p["elastic_modulus"] = json!("210 GPa");
    p["allowable_deflection"] = json!("0.1 mm");
    p["allowable_tilt"] = json!("0.1 deg");
    let r = shaft(&mut s, p.clone());
    let stiff = 210_000.0 * 2500.0 * PI;
    let (out, lean) = (1000.0 * 8e6 / (48.0 * stiff), 1000.0 * 1000.0 * 40_000.0 / (16.0 * stiff));
    assert!((out - 0.101_05).abs() < 1e-5 && (lean - 1.5157).abs() < 1e-4, "{out} {lean}");
    close(&r["shaft"]["max_deflection_mm"], out);
    assert_eq!((&r["shaft"]["max_deflection_at_mm"], &r["shaft"]["deflections"][0]["at_mm"]), (&json!(100.0), &json!(100.0)));
    close(&r["shaft"]["deflections"][0]["deflection_mm"], out);
    close(&r["shaft"]["reactions"][0]["tilt_mrad"], lean);
    close(&r["shaft"]["reactions"][1]["tilt_mrad"], -lean);
    close(&r["shaft"]["max_tilt_mrad"], lean);
    assert_eq!(check(&r, "shaft.max_deflection_mm")["status"], "over_allowable");
    let tilt = check(&r, "shaft.max_tilt_mrad");
    assert_eq!(tilt["status"], "within_allowable");
    close(&tilt["allowable"], 0.1 * PI / 0.18);
    assert!(r["not_checked"].as_array().unwrap().iter().all(|row| row["what"] != "deflection"), "it is looked at now");
    // Turned round, it bends the other way and is held to the same value.
    p["load"]["force"] = json!(-1000);
    let r = shaft(&mut s, p);
    close(&r["shaft"]["max_deflection_mm"], -out);
    assert_eq!(check(&r, "shaft.max_deflection_mm")["status"], "over_allowable");
}

/// By hand: 20 mm up to a shoulder 40 mm from the first support, 40 mm from there on, 1000 N in the
/// middle. 500 N · 40 mm on 250π mm³ are 80/π MPa at the shoulder, 50 N·m on 2000π mm³ only 25/π
/// in the middle.
#[test]
fn a_stepped_shaft_is_worst_where_it_is_thin() {
    let mut s = crate::session();
    let sections = json!([{"length": 50, "diameter": 20}, {"length": "17 cm", "diameter": 40}]);
    let p = json!({"sections": sections, "sections_from": -10, "supports": [0, 200], "load": {"at": 100, "force": 1000}, "torque": 0});
    let r = shaft(&mut s, p.clone());
    assert_eq!((&r["shaft"]["max_bending_moment_nm"], &r["shaft"]["second_moment_mm4"]), (&json!(50.0), &Value::Null));
    close(&r["shaft"]["bending_stress_mpa"], 80.0 / PI);
    close(&r["shaft"]["equivalent_stress_mpa"], 80.0 / PI);
    assert_eq!(r["shaft"]["critical_at_mm"], 40.0);
    let mut says = |change: &dyn Fn(&mut Value), part: &str| {
        let mut p = p.clone();
        change(&mut p);
        let e = refusal(&mut s, json!({"shaft": p}));
        assert!(e.contains(part), "{e}");
    };
    says(&|p| p["supports"][1] = json!(211), "`shaft.supports[1]`: 211 mm is beyond the sections, which go from -10 to 210 mm");
    says(&|p| p["load"]["at"] = json!(-20), "`shaft.load.at`: -20 mm is beyond the sections");
    says(&|p| p["diameter"] = json!(20), "`shaft.sections` with one of each per section");
    says(&|p| p["sections"][1]["bore"] = json!(40), "`shaft.sections[1].bore`: 40 mm is not smaller");
    let alone = refusal(&mut s, json!({"shaft": {"sections_from": 5}}));
    assert!(alone.contains("goes with `shaft.sections`"), "{alone}");
}

/// A shaft of 20 mm with its middle half 30 mm thick, by the work a unit load does:
/// `F/(6E)·(50³/I₁ + (100³ − 50³)/I₂)` out in the middle, with I₁ = 2500π and I₂ = 12656.25π mm⁴.
#[test]
fn a_stepped_shaft_measured_on_the_model_bends_by_each_section() {
    let mut s = crate::session();
    for (name, from, length, radius) in [("End", 0, 50, 10), ("Middle", 50, 100, 15)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, from], "axis": [0, 0, 1], "radius": radius, "height": length, "operation": "new", "body_name": name}),
        );
    }
    let mut section = |body: &str| {
        let pick = json!({"body": body, "face": round(&mut s, body).0});
        json!({"length": pick, "diameter": pick})
    };
    let sections = json!([section("End"), section("Middle"), section("End")]);
    let r = shaft(&mut s, json!({"sections": sections, "supports": [0, 200], "load": {"at": 100, "force": 1000}, "elastic_modulus": 210_000}));
    let out = 1000.0 / (6.0 * 210_000.0) * (125_000.0 / (2500.0 * PI) + 875_000.0 / (12_656.25 * PI));
    close(&r["shaft"]["max_deflection_mm"], out);
    assert_eq!((&input(&r, "shaft.sections[1].length")["source"], &r["warnings"]), (&json!("measured"), &Value::Null));
}

/// By hand: 50 K more make 20 mm of steel (12e-6 1/K) 0.012 mm larger and a 20.05 mm bronze bore
/// (18e-6 1/K) 0.018 045 mm: 0.05 mm of clearance become 0.056 045. With the shaft alone 250 K
/// warmer, its 0.06 mm use up more than there is.
#[test]
fn a_warm_bushing_and_shaft_leave_another_clearance() {
    let mut s = crate::session();
    let clearance = json!({
        "bore": 20.05, "shaft": 20, "bushing_expansion": "18 ppm/K", "shaft_expansion": 12e-6, "bushing_rise": "90 °F", "shaft_rise": 50, "required": 0.05
    });
    let r = bushing(&mut s, json!({"clearance": clearance}));
    close(&r["bushing"]["clearance_mm"], 0.05);
    close(&r["bushing"]["running_clearance_mm"], 0.056_045);
    let running = check(&r, "bushing.running_clearance_mm");
    assert_eq!((&running["status"], &running["required"], &running["allowable"]), (&json!("within_allowable"), &json!(0.05), &Value::Null));
    // A part that gets no warmer needs no coefficient.
    let clearance = json!({"bore": 20.05, "shaft": 20, "shaft_expansion": 12e-6, "bushing_rise": 0, "shaft_rise": 250, "required": 0.01});
    let r = bushing(&mut s, json!({"clearance": clearance}));
    close(&r["bushing"]["running_clearance_mm"], -0.01);
    assert_eq!((&r["status"], &check(&r, "bushing.running_clearance_mm")["status"]), (&json!("under_required"), &json!("under_required")));
    assert!(r["warnings"][0].as_str().unwrap().contains("binds"));
    // Whether it gets warmer is asked, not taken for no.
    let r = bushing(&mut s, json!({"clearance": {"bore": 20.05, "shaft": 20, "shaft_rise": 0}}));
    close(&r["bushing"]["clearance_mm"], 0.05);
    let says = "not given: `clearance.bushing_expansion`, `clearance.bushing_rise` (0 when it gets no warmer)";
    assert_eq!(why(&r, "not_calculated", "bushing.running_clearance_mm"), says);
}

/// By hand from the solution for a short bushing: 10 mm long on 20 mm, 0.1 mm of clearance, 50 mPa·s
/// and 3000 rpm (π m/s = 1000π mm/s) with the shaft halfway to the wall carry
/// `μ·U·l³/(4c²) · e/(1 − e²)² · √(16e² + π²(1 − e²))` with c 0.05 mm, and leave 0.05 · (1 − 0.5) mm of
/// film, less the sixth it may be too thick by.
#[test]
fn a_short_bushings_film_and_where_none_is_named() {
    let mut s = crate::session();
    let load = 50e-9 * 1000.0 * PI * 1000.0 / 0.01 * (0.5 / 0.5625) * (4.0 + PI * PI * 0.75).sqrt();
    assert!((load - 47.15).abs() < 0.01, "{load}");
    let clearance = json!({"bore": 20.1, "shaft": 20, "bushing_rise": 0, "shaft_rise": 0});
    let film = json!({"viscosity": "0.05 Pa·s", "required": 0.02});
    let base = json!({"force": load, "diameter": 20, "length": 10, "speed": -3000, "clearance": clearance, "film": film});
    let r = bushing(&mut s, base.clone());
    close(&r["bushing"]["off_centre"], 0.5);
    close(&r["bushing"]["least_film_mm"], 0.025 / 1.2);
    assert_eq!(check(&r, "bushing.least_film_mm")["status"], "within_allowable");
    let assumed = r["assumptions"].as_array().unwrap().iter().any(|a| a.as_str().unwrap().contains("no longer than half its diameter"));
    assert!(assumed, "{}", r["assumptions"]);
    for (field, value, part) in [
        ("length", json!(10.1), "no longer than 0.5 of its diameter"),
        ("force", json!(1000), "more than 0.7 of the way to the wall"),
        ("speed", json!(0), "standstill"),
        ("clearance", json!({"bore": 20, "shaft": 20, "bushing_rise": 0, "shaft_rise": 0}), "no clearance is left"),
        ("clearance", Value::Null, "the running clearance (`clearance`)"),
        ("film", json!({}), "`film.viscosity`"),
    ] {
        let mut p = base.clone();
        p[field] = value;
        let r = bushing(&mut s, p);
        assert_eq!((&r["bushing"]["least_film_mm"], &r["bushing"]["off_centre"]), (&Value::Null, &Value::Null), "{field}");
        assert!(why(&r, "not_calculated", "bushing.least_film_mm").contains(part), "{field}: {}", r["not_calculated"]);
    }
}

/// By hand: a rating of 10 kN over 1 kN is 10, so balls last 10³ = 1000 million turns, at 1000 rpm
/// 1e9/60 000 = 16 666.7 h. Rollers at eight times their load last 8^(10/3) = 2^10 million.
#[test]
fn a_bearings_basic_and_adjusted_life() {
    let mut s = crate::session();
    let mut p = json!({"kind": "ball", "equivalent_load": "1 kN", "rating": "10 kN", "speed": 1000, "required_hours": 16_000});
    let r = bearing(&mut s, p.clone());
    let life = &r["bearings"][0];
    assert_eq!((&life["equivalent_load_n"], &life["basic_life_mrev"]), (&json!(1000.0), &json!(1000.0)));
    close(&life["basic_life_h"], 1e9 / 60_000.0);
    // The adjusted life is another one, and is there only with both its factors.
    assert_eq!((&life["adjusted_life_mrev"], &life["adjusted_life_h"]), (&Value::Null, &Value::Null));
    let says = "not given: `reliability_factor`, `condition_factor` (1 to leave the conditions out)";
    assert_eq!(why(&r, "not_calculated", "bearings[0].adjusted_life_mrev"), says);
    assert_eq!((&r["status"], &check(&r, "bearings[0].basic_life_h")["required"]), (&json!("within_allowable"), &json!(16_000.0)));
    p["reliability_factor"] = json!(0.5);
    p["condition_factor"] = json!(1.2);
    let r = bearing(&mut s, p);
    assert_eq!((&r["bearings"][0]["basic_life_mrev"], &r["bearings"][0]["adjusted_life_mrev"]), (&json!(1000.0), &json!(600.0)));
    close(&r["bearings"][0]["adjusted_life_h"], 10_000.0);
    assert_eq!((&r["status"], &check(&r, "bearings[0].adjusted_life_h")["status"]), (&json!("under_required"), &json!("under_required")));
    let r = bearing(&mut s, json!({"kind": "roller", "radial": -1000, "axial": 0, "rating": 8000, "speed": 60}));
    close(&r["bearings"][0]["basic_life_mrev"], 1024.0);
}

/// By hand with factors of 0.5 and 2: 0.5·900 + 2·500 = 1450 N; of 100 N along the shaft they would
/// make 650 N, less than the radial load alone, which then counts.
#[test]
fn a_bearings_equivalent_load_needs_the_catalogues_factors() {
    let mut s = crate::session();
    for (axial, load) in [(-500, 1450.0), (100, 900.0)] {
        let r = bearing(&mut s, json!({"radial": 900, "axial": axial, "x": 0.5, "y": 2}));
        assert_eq!(r["bearings"][0]["equivalent_load_n"], load);
    }
    let r = bearing(&mut s, json!({"radial": 900, "axial": 100}));
    let says = "not given: `x`, the catalogue's radial factor, `y`, the catalogue's axial factor";
    assert_eq!(why(&r, "not_calculated", "bearings[0].equivalent_load_n"), says);
    let r = bearing(&mut s, json!({"radial": 900}));
    assert!(why(&r, "not_calculated", "bearings[0].equivalent_load_n").contains("`axial` (0 when nothing pushes along the shaft)"));
}

/// Without a rating, a kind, a load or a speed there is no life, and the reply says why.
#[test]
fn a_bearing_without_a_rating_has_no_life() {
    let mut s = crate::session();
    let whole = json!({"kind": "ball", "equivalent_load": 1000, "rating": 10_000, "speed": 1000, "reliability_factor": 1, "condition_factor": 1});
    for (field, value, missing) in [
        ("rating", Value::Null, "`rating`, the supplier's dynamic load rating"),
        ("kind", Value::Null, "`kind` (ball or roller)"),
        ("equivalent_load", Value::Null, "the equivalent load"),
        ("equivalent_load", json!(0), "nothing loads the bearing"),
    ] {
        let mut p = whole.clone();
        p[field] = value;
        let r = bearing(&mut s, p);
        for result in ["basic_life_mrev", "basic_life_h", "adjusted_life_mrev", "adjusted_life_h"] {
            assert_eq!(r["bearings"][0][result], Value::Null, "{field}: {result}");
            why(&r, "not_calculated", &format!("bearings[0].{result}"));
        }
        assert!(why(&r, "not_calculated", "bearings[0].basic_life_mrev").contains(missing), "{field}: {}", r["not_calculated"]);
        assert_eq!(r["status"], "not_checked");
    }
    let mut p = whole;
    p["speed"] = json!(0);
    let r = bearing(&mut s, p);
    assert_eq!((&r["bearings"][0]["basic_life_mrev"], &r["bearings"][0]["basic_life_h"]), (&json!(1000.0), &Value::Null));
    assert!(why(&r, "not_calculated", "bearings[0].adjusted_life_h").contains("standstill"));
    // So heavy a load is worked out, and pointed out.
    let r = bearing(&mut s, json!({"kind": "ball", "equivalent_load": 6000, "rating": 10_000}));
    assert!(r["warnings"][0].as_str().unwrap().contains("more than half the rating"), "{r}");
}

/// The bearings take what the shaft puts on their supports (700 and 900 N, and 500 N along it on the
/// second), and say so. By hand 9 kN over 900 N make 1000 million turns, and 0.5·900 + 2·500 =
/// 1450 N with the push.
#[test]
fn bearings_take_their_loads_from_the_shaft() {
    let mut s = crate::session();
    let loads = json!([{"at": 50, "force": 600}, {"at": 150, "force": 1000}]);
    let ball = |support: &str| json!({"support": support, "kind": "ball", "rating": 9000});
    let mut p = json!({"shaft": {"supports": [0, 200], "load": loads}, "bearings": [ball("first"), ball("second")]});
    let r = run(&mut s, CMD, p.clone());
    assert_eq!((&r["bearings"][0]["equivalent_load_n"], &r["bearings"][1]["equivalent_load_n"]), (&json!(700.0), &json!(900.0)));
    close(&r["bearings"][1]["basic_life_mrev"], 1000.0);
    let taken = input(&r, "bearings[1].radial");
    assert_eq!((&taken["source"], &taken["calculated_from"]), (&json!("calculated"), &json!("shaft.reactions[1].force_n")));

    let along = input(&r, "bearings[1].axial");
    assert_eq!((&along["value"], &along["calculated_from"]), (&json!(0.0), &json!("shaft.load")));

    p["shaft"]["load"][0]["axial"] = json!(500);
    p["bearings"][1]["x"] = json!(0.5);
    p["bearings"][1]["y"] = json!(2);
    let r = run(&mut s, CMD, p.clone());
    let says = "not given: what the shaft's `support` holds along its axis (or `axial`)";
    assert!(why(&r, "not_calculated", "bearings[0].equivalent_load_n").starts_with(says), "{}", r["not_calculated"]);
    p["shaft"]["axial_support"] = json!("second");
    let r = run(&mut s, CMD, p.clone());
    assert_eq!((&r["bearings"][0]["equivalent_load_n"], &r["bearings"][1]["equivalent_load_n"]), (&json!(700.0), &json!(1450.0)));
    // A load named in the call goes before the shaft's; without a shaft there is none to take.
    p["bearings"][1]["axial"] = json!(100);
    assert_eq!(run(&mut s, CMD, p.clone())["bearings"][1]["equivalent_load_n"], 900.0);
    let r = run(&mut s, CMD, json!({"bearings": [ball("first")]}));
    assert!(why(&r, "not_calculated", "bearings[0].equivalent_load_n").contains("the shaft's reaction at `support` (or `radial`)"));
    let e = refusal(&mut s, json!({"bearings": [{"support": "first", "equivalent_load": 5}]}));
    assert!(e.contains("`bearings[0]`: give `equivalent_load`, or the loads and factors"), "{e}");
}

/// What a result was worked out from counts in its basis, the choices beside the values too.
#[test]
fn another_choice_outdates_the_result() {
    let mut s = crate::session();
    let mut p = json!({
        "shaft": {"supports": [0, 200], "load": {"at": 50, "force": 600}, "hypothesis": "distortion_energy"},
        "bearings": [{"support": "first", "kind": "ball", "rating": 9000}]
    });
    p["previous"] = run(&mut s, CMD, p.clone())["basis"].clone();
    assert_eq!(run(&mut s, CMD, p.clone())["outdated"], false);
    for (part, field, value) in [("shaft", "hypothesis", "maximum_shear"), ("shaft", "axial_support", "first"), ("bearings", "kind", "roller")] {
        let mut other = p.clone();
        let on = if part == "shaft" { &mut other["shaft"] } else { &mut other["bearings"][0] };
        on[field] = json!(value);
        assert_eq!(run(&mut s, CMD, other)["outdated"], true, "{field}");
    }
}

/// The issue's third acceptance test: a pin of ⌀20 × 25 mm and a bushing with a bore of ⌀20.1 × 10 mm
/// go out as STEP with their own diameter and length dimensions. Read back, the file's dimensions say
/// what the check measures on the faces they are on, and the check gives what it gave before.
#[test]
fn a_shaft_and_bushing_are_the_same_after_step_with_their_dimensions() {
    use solidcraft_kernel::{PmiItem, PmiMeasured, PmiSize};

    let mut s = crate::session();
    let round_part = |s: &mut Session, name: &str, x: f64, radius: f64, height: f64, more: Value| {
        let mut p = json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": radius, "height": height});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(s, "solid.cylinder", p);
        name.to_string()
    };
    round_part(&mut s, "Pin", 0.0, 10.0, 25.0, json!({"operation": "new", "body_name": "Pin"}));
    round_part(&mut s, "Bushing", 100.0, 15.0, 10.0, json!({"operation": "new", "body_name": "Bushing"}));
    round_part(&mut s, "Bushing", 100.0, 10.05, 10.0, json!({"operation": "cut", "bodies": ["Bushing"]}));
    for (view, body, kind, picks) in [
        ("top", "Pin", "diameter", json!([{"edge": [0, 10, 25]}])),
        ("top", "Bushing", "diameter", json!([{"edge": [100, 10.05, 10]}])),
        ("front", "Pin", "vertical", json!([{"vertex": [10, 0, 0]}, {"vertex": [10, 0, 25]}])),
        ("front", "Bushing", "vertical", json!([{"vertex": [110.05, 0, 0]}, {"vertex": [110.05, 0, 10]}])),
    ] {
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": view}}))["plane"].clone();
        let named = |pick: &Value| {
            let mut pick = pick.clone();
            pick["body"] = json!(body);
            pick
        };
        let picks: Vec<Value> = picks.as_array().unwrap().iter().map(named).collect();
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": picks, "type": kind, "text_at": [50, 40]}));
    }
    // The hole of the bushing, not its outside.
    let wall = |s: &mut Session, body: &str, diameter: f64| {
        let faces = run(s, "model.faces", json!({"body": body}))["faces"].clone();
        let walls = faces.as_array().unwrap().iter().filter(|f| f["surface_type"] == "cylinder").map(|f| f["index"].clone());
        walls.into_iter().find(|index| {
            let r = run(s, CMD, json!({"bushing": {"diameter": {"body": body, "face": index}}}));
            (input(&r, "bushing.diameter")["value"].as_f64().unwrap() - diameter).abs() < 1e-9
        })
    };
    let check_parts = |s: &mut Session, [pin, bushing]: [&str; 2], previous: Value| {
        let shaft = json!({"body": pin, "face": wall(s, pin, 20.0).unwrap()});
        let bore = json!({"body": bushing, "face": wall(s, bushing, 20.1).unwrap()});
        run(
            s,
            CMD,
            json!({
                "shaft": {"diameter": shaft, "supports": [0, 25], "load": {"at": 12.5, "force": 1000}, "torque": 0},
                "bushing": {
                    "force": 1000, "diameter": shaft, "length": bore, "speed": 3000,
                    "clearance": {"bore": bore, "shaft": shaft, "bushing_rise": 0, "shaft_rise": 0}
                },
                "previous": previous
            }),
        )
    };
    let before = check_parts(&mut s, ["Pin", "Bushing"], Value::Null);
    // By hand: 1000 N · 25 mm / 4 on 250π mm³, and 1000 N on 20 × 10 mm.
    close(&before["shaft"]["bending_stress_mpa"], 25.0 / PI);
    close(&before["bushing"]["pressure_mpa"], 5.0);
    close(&before["bushing"]["clearance_mm"], 0.1);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shaft.step");
    let written = run(&mut s, "file.export_step", json!({"path": path, "pmi": true}))["pmi"].clone();
    assert_eq!((&written["dimensions"], &written["not_written"]), (&json!(4), &Value::Null), "{written}");

    let text = std::fs::read_to_string(&path).unwrap();
    let read = solidcraft_kernel::step_import(&text).unwrap();
    let pmi = solidcraft_kernel::step_read_pmi(&text, &read.bodies).unwrap();
    assert!(pmi.not_read.is_empty(), "{:?}", pmi.not_read);
    let mut s = crate::session();
    let opened = run(&mut s, "file.insert_step", json!({"path": path, "pmi": true}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let mut seen = Vec::new();
    for dimension in &pmi.pmi.dimensions {
        let (what, items) = match &dimension.measured {
            PmiMeasured::Size { size: PmiSize::Diameter, items } => ("diameter", items),
            PmiMeasured::Distance { from, .. } => ("length", from),
            other => panic!("{other:?}"),
        };
        let body = match &items[0] {
            PmiItem::Face(f) => f.body,
            PmiItem::Edge(e) => e.body,
            PmiItem::Vertex(v) => v.body,
            PmiItem::Centre(f) => f.body,
        };
        // The dimension is on this body: what it says is what is measured there.
        let diameter = if names[body].contains("Pin") { 20.0 } else { 20.1 };
        let pick = json!({"body": names[body], "face": wall(&mut s, &names[body], diameter).unwrap()});
        let r = bushing(&mut s, json!({"diameter": pick, "length": pick}));
        close(&input(&r, &format!("bushing.{what}"))["value"], dimension.value);
        seen.push((what, (dimension.value * 1e6).round() / 1e6));
    }
    seen.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)));
    assert_eq!(seen, [("diameter", 20.0), ("diameter", 20.1), ("length", 10.0), ("length", 25.0)]);

    let named = |part: &str| names.iter().find(|n| n.contains(part)).unwrap().as_str();
    let after = check_parts(&mut s, [named("Pin"), named("Bushing")], before["basis"].clone());
    assert_eq!((&after["outdated"], &after["basis"]), (&json!(false), &before["basis"]));
    close(&after["shaft"]["bending_stress_mpa"], 25.0 / PI);
    close(&after["bushing"]["pressure_mpa"], 5.0);
    // The dimensions themselves are not brought in as annotations yet, and the import says so.
    let left = opened["pmi"]["not_read"].as_array().unwrap();
    assert_eq!(left.iter().filter(|l| l.as_str().unwrap().contains("dimensions are not brought in yet")).count(), 4, "{opened}");
}
