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
    ] {
        refusal(&mut s, bad);
    }
    let r = shaft(&mut s, json!({"diameter": 20, "bore": 0, "supports": [-9e8, 9e8], "load": {"at": 0, "force": "1e6 kN"}, "torque": 0}));
    assert!(r["shaft"]["equivalent_stress_mpa"].as_f64().unwrap().is_finite());
    assert_eq!(s.doc_revision(), revision);
}
