use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_engine::schema::parameter_goal::{ParameterGoal, ParameterGoalParams};

use crate::Session;
use crate::schema::tests::conforms;
use crate::schema::{input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A search on `s`, which fits its schemas and leaves the design as it was.
fn find(s: &mut Session, p: Value) -> Value {
    let (doc, revision) = (s.doc.clone(), s.revision);
    let asked = input_schema_for::<ParameterGoalParams>();
    assert!(conforms(asked.as_value(), asked.as_value(), &p), "{p}");
    let found = run(s, "inspect.parameter_goal", p);
    let reply = output_schema_for::<ParameterGoal>();
    assert!(conforms(reply.as_value(), reply.as_value(), &found), "{found}");
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc) && s.revision == revision, "the design is as it was");
    found
}

fn near(v: &Value, wanted: f64, by: f64) -> bool {
    v.as_f64().is_some_and(|v| (v - wanted).abs() <= by)
}

/// A 100 x 10 plate as thick as `wall` (2 mm), and a 10 mm cube beside it.
fn plate() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "wall", "expression": "2 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": "wall", "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "operation": "new", "body_name": "Cube"}));
    s
}

#[test]
fn a_volume_or_a_mass_gives_the_value() {
    let mut s = plate();
    let r = find(&mut s, json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "volume", "item": "Plate", "target": 1340}));
    assert_eq!((&r["reached"], &r["unit"]), (&json!(true), &json!("mm3")), "{r}");
    assert!(near(&r["value"], 1.34, 1e-4) && near(&r["result"], 1340.0, 0.02), "{r}");
    // Both bodies: the cube adds 1000 mm³.
    let r = find(&mut s, json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "volume", "target": 2340}));
    assert!(near(&r["value"], 1.34, 1e-4), "{r}");
    // Twice the mass the plate has now.
    let now = run(&mut s, "inspect.measure", json!({"bodies": ["Plate"]}))["total"]["mass_g"].as_f64().unwrap_or_default();
    let r = find(&mut s, json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "mass", "item": "Plate", "target": 2.0 * now}));
    assert!(r["unit"] == "g" && near(&r["value"], 4.0, 1e-3) && near(&r["result"], 2.0 * now, now * 1e-4), "{r}");
}

#[test]
fn a_step_gives_the_nearest_value_to_make() {
    let r = find(&mut plate(), json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "volume", "item": "Plate", "target": 1340, "step": 0.1}));
    assert_eq!((&r["reached"], &r["value"]), (&json!(true), &json!(1.3)), "{r}");
    assert!(near(&r["result"], 1300.0, 1e-6), "{r}");
}

#[test]
fn a_target_out_of_reach_says_how_near_it_comes() {
    let r = find(&mut plate(), json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "volume", "item": "Plate", "target": 9000}));
    assert_eq!((&r["reached"], &r["value"]), (&json!(false), &json!(5.0)), "{r}");
    assert!(near(&r["result"], 5000.0, 1e-6), "{r}");
}

#[test]
fn a_value_at_which_a_feature_fails_does_not_count_and_names_it() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "soft", "expression": "1 mm"}));
    run(&mut s, "solid.fillet", json!({"body": "Cube", "edges": [[0, 55, 10]], "radius": "soft", "name": "Soft edge"}));
    // A 10 mm cube can't take a 40 mm round.
    let r = find(&mut s, json!({"parameter": "soft", "from": 1, "to": 40, "goal": "volume", "item": "Cube", "target": 960}));
    let failed = |t: &Value| t["error"].as_str().is_some_and(|why| why.contains("Soft edge")) && t.get("result").is_none();
    assert!(r["tries"].as_array().is_some_and(|tries| tries.iter().any(failed)), "{r}");
    // A round of r takes (1 - π/4) r² off each mm of the edge.
    let wanted = (40.0 / (10.0 * (1.0 - std::f64::consts::FRAC_PI_4))).sqrt();
    assert!(r["reached"] == true && near(&r["value"], wanted, 0.01), "{r}: {wanted}");
}

#[test]
fn a_kept_measurement_gives_the_value() {
    let mut s = plate();
    run(&mut s, "measurement.add", json!({"name": "Height", "value": "length", "items": [{"type": "edge", "body": "Plate", "at": [0, 0, 1]}]}));
    let r = find(&mut s, json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "measurement", "item": "Height", "target": 3.25}));
    assert!(r["reached"] == true && r["unit"] == "mm" && near(&r["value"], 3.25, 1e-3), "{r}");
}

#[test]
fn what_it_cannot_search_is_refused() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "label", "expression": "A1", "unit": "text"}));
    let good = json!({"parameter": "wall", "from": 0.5, "to": 5, "goal": "volume", "target": 1340});
    for (change, why) in [
        (json!({"parameter": "nope"}), "no number parameter `nope`"),
        (json!({"parameter": "label"}), "no number parameter `label`"),
        (json!({"to": 0.5}), "smaller than `to`"),
        (json!({"step": 20}), "two multiples of `step`"),
        (json!({"step": 0}), "`step` must be"),
        (json!({"to": 1e300}), "must be numbers"),
        (json!({"goal": "measurement"}), "must name the kept measurement"),
        (json!({"goal": "measurement", "item": "Gap"}), "no kept measurement `Gap`"),
        (json!({"item": "Nobody"}), "Nobody"),
        (json!({"goal": "price"}), "price"),
    ] {
        let mut p = good.clone();
        for (key, value) in change.as_object().into_iter().flatten() {
            p[key.as_str()] = value.clone();
        }
        let error = s.execute("inspect.parameter_goal", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(why), "{p}: {error}");
    }
}

/// A size at which the round fails already is no answer either: the search is often started from one.
#[test]
fn a_design_that_fails_now_is_searched_too() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "soft", "expression": "1 mm"}));
    run(&mut s, "solid.fillet", json!({"body": "Cube", "edges": [[0, 55, 10]], "radius": "soft", "name": "Soft edge"}));
    run(&mut s, "parameters.change", json!({"name": "soft", "expression": "40 mm"}));
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "the round fails at 40 mm");
    let ask = |target: f64| json!({"parameter": "soft", "from": 1, "to": 40, "goal": "volume", "item": "Cube", "target": target, "step": 0.5});
    // 4 mm gives 965.7 mm³ and 4.5 mm 956.5 mm³.
    let r = find(&mut s, ask(960.0));
    assert_eq!((&r["reached"], &r["value"]), (&json!(true), &json!(4.5)), "{r}");
    // Without the round the cube has its 1000 mm³, which no round gives.
    let r = find(&mut s, ask(1000.0));
    assert_eq!((&r["reached"], &r["value"]), (&json!(false), &json!(1.0)), "{r}");
}

/// A count takes no fractions: with a step of 1 it is found.
#[test]
fn a_count_is_found_in_steps_of_one() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "holes", "expression": "5", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Strip"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 10, -5], "axis": [0, 0, 1], "radius": 2, "height": 20, "operation": "cut", "name": "Bore"}));
    let along = json!({"features": ["Bore"], "dir1": [1, 0, 0], "count1": "holes", "spacing1": 15});
    run(&mut s, "solid.pattern.rectangular", along);
    let target = 20_000.0 - 7.0 * 20.0 * std::f64::consts::PI;
    let r = find(&mut s, json!({"parameter": "holes", "from": 2.5, "to": 10, "goal": "volume", "target": target, "step": 1}));
    assert_eq!((&r["reached"], &r["value"], &r["expression"]), (&json!(true), &json!(7.0), &json!("7")), "{r}");
    assert!(r["tries"].as_array().is_some_and(|tries| tries.len() <= 4), "{r}");
}

/// The ends are tried as they are given: 16.78 / 0.000001 is a little over 16780000.
#[test]
fn the_ends_are_tried_as_given() {
    let r = find(&mut plate(), json!({"parameter": "wall", "from": 16.78, "to": 32.16, "goal": "volume", "item": "Plate", "target": 1}));
    assert_eq!((&r["tries"][0]["value"], &r["tries"][1]["value"], &r["expression"]), (&json!(16.78), &json!(32.16), &json!("16.78 mm")), "{r}");
}

/// Only whole steps between the ends are tried, with every digit of the step.
#[test]
fn whole_steps_between_the_ends_are_tried() {
    let ends = |from: f64, to: f64, step: f64| {
        let p = json!({"parameter": "wall", "from": from, "to": to, "goal": "volume", "item": "Plate", "target": 1e9, "step": step});
        let r = find(&mut plate(), p);
        (r["tries"][0]["value"].clone(), r["tries"][1]["value"].clone())
    };
    assert_eq!(ends(100.01, 300.0, 100.0), (json!(200.0), json!(300.0)), "100 is below 100.01");
    assert_eq!(ends(1.0, 5.0, 0.12345678912), (json!(1.11111110208), json!(4.9382715648)));
}

/// A body left out of the mass weighs nothing, which is a result and not a body that is missing.
#[test]
fn a_body_left_out_of_the_mass_weighs_nothing() {
    let mut s = plate();
    run(&mut s, "body.mass", json!({"body": "Plate", "include": false}));
    let ask = |target: f64| json!({"parameter": "wall", "from": 1, "to": 5, "goal": "mass", "item": "Plate", "target": target});
    let r = find(&mut s, ask(0.0));
    assert!(r["reached"] == true && r["result"] == 0.0, "{r}");
    let r = find(&mut s, ask(5.0));
    assert!(r["reached"] == false && r["result"] == 0.0, "{r}");
}

/// Two kept measurements with one name: which is meant can't be told.
#[test]
fn a_measurement_name_given_twice_is_refused() {
    let mut s = plate();
    for x in [0, 100] {
        run(&mut s, "measurement.add", json!({"name": "Height", "value": "length", "items": [{"type": "edge", "body": "Plate", "at": [x, 0, 1]}]}));
    }
    let p = json!({"parameter": "wall", "from": 1, "to": 5, "goal": "measurement", "item": "Height", "target": 3});
    let error = s.execute("inspect.parameter_goal", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("2 kept measurements are called `Height`"), "{error}");
}

/// The numbers are in the parameter's own unit, which is mm for a size a feature made in a design in
/// inches, where a plain number typed for it would be in inches.
#[test]
fn values_are_in_the_parameters_own_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "1 in", "unit": "in"}));
    run(&mut s, "solid.box", json!({"length": "4 in", "width": "wide", "height": "1 in", "body_name": "Bar"}));
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let length = list["parameters"].as_array().and_then(|rows| rows.iter().find(|row| row["expression"] == "4 in")).cloned().unwrap_or_default();
    assert_eq!(length["unit"], "mm", "{length}");
    let inches = 25.4 * 25.4 * 25.4;
    let r = find(&mut s, json!({"parameter": length["name"], "from": 20, "to": 200, "goal": "volume", "target": 2.5 * inches}));
    assert!(r["reached"] == true && near(&r["value"], 63.5, 1e-3), "{r}");
    run(&mut s, "parameters.change", json!({"name": length["name"], "expression": r["expression"]}));
    assert!(near(&run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"], 2.5 * inches, 1.0), "{r}");
    let r = find(&mut s, json!({"parameter": "wide", "from": 0.5, "to": 4, "goal": "volume", "target": 5.0 * inches}));
    assert!(near(&r["value"], 2.0, 1e-4) && r["expression"].as_str().is_some_and(|e| e.ends_with(" in")), "{r}");
}
