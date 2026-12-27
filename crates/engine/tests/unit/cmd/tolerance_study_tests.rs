//! `tolerance.study.evaluate` (#36586): the reply against hand-derived values, and what it refuses.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run_in(s: &mut Session, p: &Value) -> Value {
    s.execute("tolerance.study.evaluate", p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn run(p: &Value) -> Value {
    run_in(&mut crate::session(), p)
}

fn refusal(p: &Value) -> String {
    let e = crate::session().execute("tolerance.study.evaluate", p).unwrap_err().to_string();
    e.strip_prefix("invalid parameters for `tolerance.study.evaluate`: ").unwrap_or_else(|| panic!("{e}")).to_string()
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-12, "{v} is not {want}");
}

fn size(id: &str, nominal: &str, limits: Value) -> Value {
    json!({"id": id, "nominal": {"expression": nominal}, "limits": limits})
}

fn deviations(lower: &str, upper: &str) -> Value {
    json!({"deviations": {"lower": lower, "upper": upper}})
}

/// One measure `gap` of `rows` (id, factor) over `variables`.
fn study(variables: Value, rows: &[(&str, f64)], requirement: Value) -> Value {
    let linear: Vec<Value> = rows.iter().map(|(id, factor)| json!({"variable": id, "factor": factor})).collect();
    json!({"definition": {
        "variables": variables,
        "measures": [{"id": "gap", "name": "Assembly gap", "equation": {"linear": linear}, "requirement": requirement}]
    }})
}

/// The request in #36586's concept, with the insert's and the housing's tolerance to choose.
fn gap(housing: &str, insert: &str, requirement: Value) -> Value {
    let mut p = study(
        json!([
            size("housing", "30 mm", deviations(&format!("-{housing}"), housing)),
            size("insert", "29.6 mm", deviations(&format!("-{insert}"), insert))
        ]),
        &[("housing", 1.0), ("insert", -1.0)],
        requirement,
    );
    p["definition"]["name"] = json!("Insert in housing");
    p["definition"]["variables"][0]["name"] = json!("Housing span");
    p["definition"]["variables"][1]["name"] = json!("Insert");
    p
}

/// The example of #36586: 30 - 29.6 = 0.4, from 29.7 - 30 = -0.3 to 30.3 - 29.2 = 1.1, against 0 to 1.
#[test]
fn the_housing_and_insert_example_names_both_violated_limits() {
    let r = run(&gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm", "upper": "1 mm"})));
    assert_eq!((&r["name"], &r["satisfied"]), (&json!("Insert in housing"), &json!(false)));
    let m = &r["measures"][0];
    assert_eq!((&m["id"], &m["name"], &m["status"]), (&json!("gap"), &json!("Assembly gap"), &json!("violated")));
    near(&m["nominal"], 0.4);
    near(&m["worst_case"]["lower"], -0.3);
    near(&m["worst_case"]["upper"], 1.1);
    near(&m["margins"]["lower"], -0.3);
    near(&m["margins"]["upper"], -0.1);
    let violations = m["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 2, "{r:#}");
    for (v, limit, required, actual, by, causes) in [
        (&violations[0], "lower", 0.0, -0.3, 0.3, [("insert", "upper", 30.0, -0.4), ("housing", "lower", 29.7, -0.3)]),
        (&violations[1], "upper", 1.0, 1.1, 0.1, [("insert", "lower", 29.2, 0.4), ("housing", "upper", 30.3, 0.3)]),
    ] {
        assert_eq!((&v["limit"], &v["nominal_outside"]), (&json!(limit), &json!(false)));
        near(&v["required"], required);
        near(&v["actual"], actual);
        near(&v["by"], by);
        assert_eq!(v["causes"].as_array().unwrap().len(), 2, "{v:#}");
        for (cause, (variable, at, size, shift)) in v["causes"].as_array().unwrap().iter().zip(causes) {
            assert_eq!((&cause["variable"], &cause["at"]), (&json!(variable), &json!(at)));
            near(&cause["size"], size);
            near(&cause["shift"], shift);
        }
    }
}

/// A fixed 11 less 10 (-0.1, +0.2): 11 - 10.2 = 0.8 to 11 - 9.9 = 1.1, the lower gap from the larger part.
#[test]
fn a_fixed_length_less_a_part_with_unequal_limits() {
    let mut p = study(json!([size("part", "10 mm", deviations("-0.1 mm", "0.2 mm"))]), &[("part", -1.0)], json!(null));
    p["definition"]["measures"][0]["equation"]["constant"] = json!("11 mm");
    let r = run(&p);
    let m = &r["measures"][0];
    near(&m["nominal"], 1.0);
    near(&m["worst_case"]["lower"], 0.8);
    near(&m["worst_case"]["upper"], 1.1);
    near(&m["contributions"][0]["size_at_lower"], 10.2);
    near(&m["contributions"][0]["size_at_upper"], 9.9);
    assert_eq!((&m["status"], &m["margins"], &r["satisfied"]), (&json!("open"), &json!({}), &json!(true)));
    // The same part given by its two sizes.
    p["definition"]["variables"][0]["limits"] = json!({"sizes": {"lower": "9.9 mm", "upper": "10.2 mm"}});
    near(&run(&p)["measures"][0]["worst_case"]["lower"], 0.8);
}

/// One part twice is one size, two parts to one drawing are two.
#[test]
fn a_part_less_itself_is_exactly_zero_and_two_parts_are_not() {
    let part = |id: &str| size(id, "10 mm", deviations("-0.1 mm", "0.1 mm"));
    let r = run(&study(json!([part("x")]), &[("x", 1.0), ("x", -1.0)], json!({"lower": "0 mm", "upper": "0 mm"})));
    let m = &r["measures"][0];
    assert_eq!((&m["nominal"], &m["worst_case"]), (&json!(0.0), &json!({"lower": 0.0, "upper": 0.0})));
    assert_eq!(m["status"], "at_limit");
    let r = run(&study(json!([part("a"), part("b")]), &[("a", 1.0), ("b", -1.0)], json!(null)));
    near(&r["measures"][0]["worst_case"]["lower"], -0.2);
    near(&r["measures"][0]["worst_case"]["upper"], 0.2);
}

/// 30 ±0.2 less 29.6 ±0.2 leaves 0 to 0.8. The parts can just touch, which meets a minimum of 0
/// here; `inspect.tolerance_stack` calls the same parts binding and keeps doing so. A limit missed by
/// a millionth is missed, whatever a display would round it to.
#[test]
fn parts_that_just_touch_are_at_the_limit() {
    let r = run(&gap("0.2 mm", "0.2 mm", json!({"lower": "0 mm"})));
    let m = &r["measures"][0];
    assert_eq!((&r["satisfied"], &m["status"], &m["violations"]), (&json!(true), &json!("at_limit"), &json!([])));
    // The open side has no margin and no failure.
    assert_eq!((&m["margins"], &m["required"]), (&json!({"lower": 0.0}), &json!({"lower": 0.0})));
    assert_eq!(run(&gap("0.2 mm", "0.2 mm", json!({"lower": "0.000001 mm"})))["satisfied"], false);
    let upper = run(&gap("0.2 mm", "0.2 mm", json!({"upper": "1 mm"})));
    assert_eq!(upper["measures"][0]["status"], "met");
    near(&upper["measures"][0]["margins"]["upper"], 0.2);
}

/// Two coated faces of 0.010 ±0.002: 0.4 - 0.02 = 0.38, half band 0.3 + 0.4 + 0.004 = 0.704. A
/// negative target is a distance and decides nothing.
#[test]
fn a_coating_is_a_variable_and_a_target_decides_nothing() {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"target": "-0.12 mm"}));
    let d = &mut p["definition"];
    d["variables"].as_array_mut().unwrap().push(size("coating", "0.01 mm", deviations("-0.002 mm", "0.002 mm")));
    d["measures"][0]["equation"]["linear"].as_array_mut().unwrap().push(json!({"variable": "coating", "factor": -2}));
    d["measures"][0]["reading"] = json!("diametral");
    let r = run(&p);
    let m = &r["measures"][0];
    near(&m["nominal"], 0.38);
    near(&m["worst_case"]["lower"], -0.324);
    near(&m["worst_case"]["upper"], 1.084);
    near(&m["target"]["distance"], 0.5);
    assert_eq!((&m["status"], &m["reading"], &r["satisfied"]), (&json!("open"), &json!("diametral"), &json!(true)));
}

/// Parameters, formulas and other units are read now; an exact size adds no width.
#[test]
fn expressions_follow_the_design() {
    let mut s = crate::session();
    let mut add = |name: &str, expression: &str| s.execute("parameters.add", &json!({"name": name, "expression": expression})).unwrap();
    add("span", "3 cm");
    add("tilt", "30 deg");
    let p = study(
        json!([size("housing", "span + 0.5 mm", json!("exact")), size("insert", "1 in", deviations("0", "0.5 mm"))]),
        &[("housing", 1.0), ("insert", -1.0)],
        json!(null),
    );
    let r = run_in(&mut s, &p);
    // 30.5 - 25.4, less up to 0.5.
    near(&r["measures"][0]["worst_case"]["lower"], 4.6);
    near(&r["measures"][0]["worst_case"]["upper"], 5.1);
    let wrong = study(json!([size("housing", "tilt", json!("exact"))]), &[("housing", 1.0)], json!(null));
    let e = s.execute("tolerance.study.evaluate", &wrong).unwrap_err().to_string();
    assert!(e.contains("row 1 `housing`: `nominal`") && e.contains("expected a length, got an angle"), "{e}");
}

/// JSON has no infinity: a distance too large for a number is refused, not left out.
#[test]
fn a_distance_past_the_largest_number_is_refused() {
    for requirement in [json!({"target": "-1e308 mm"}), json!({"upper": "-1e308 mm"})] {
        let p = study(json!([size("far", "1e308 mm", json!("exact"))]), &[("far", 1.0)], requirement);
        assert_eq!(refusal(&p), "measure `Assembly gap`: the values overflowed finite double precision");
    }
}

/// Doubles near 1e20 are 16384 apart, so 1 - 1e20 is -1e20 and the size of 1 mm would be read as 0.
/// Below 1048576 they are at most 2^-33 (1.2e-10) apart: a size beside 1 km is kept.
#[test]
fn a_size_lost_beside_its_nominal_size_is_refused() {
    let sizes = |nominal: &str, lower: &str, upper: &str| {
        study(json!([size("far", nominal, json!({"sizes": {"lower": lower, "upper": upper}}))]), &[("far", 1.0)], json!(null))
    };
    let why = |size: &str| format!("row 1 `far`: the nominal size (1e20) is too far from the size {size} to work out their difference to 1e-9 mm");
    assert_eq!(refusal(&sizes("1e20 mm", "1 mm", "2 mm")), why("1.0"));
    assert_eq!(refusal(&sizes("1e20 mm", "2 mm", "1e20 mm")), why("2.0"));
    let r = run(&sizes("1 km", "0.1 mm", "0.2 mm"));
    let ends = &r["measures"][0]["worst_case"];
    for (end, want) in [("lower", 0.1), ("upper", 0.2)] {
        assert!((ends[end].as_f64().unwrap() - want).abs() < 1.2e-10, "{ends}");
    }
}

#[test]
fn a_refused_study_names_the_row_or_the_measure() {
    let base = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm"}));
    let with = |pointer: &str, value: Value| {
        let mut p = base.clone();
        *p.pointer_mut(&format!("/definition{pointer}")).unwrap() = value;
        p
    };
    let term = |v: Value| with("/measures/0/equation/linear/1", v);
    let many = |n: usize| (0..n).map(|i| size(&format!("v{i}"), "1 mm", json!("exact"))).collect::<Vec<_>>();
    for (p, why) in [
        (term(json!({"variable": "insrt", "factor": -1})), "measure `Assembly gap`, row 2: variable `insrt` is not defined in this study"),
        (term(json!({"variable": "insert", "factor": 0})), "measure `Assembly gap`: row 2: the factor must be finite and non-zero"),
        (with("/variables/1/limits", deviations("0.05 mm", "-0.05 mm")), "row 2 `Insert`: the lower limit (0.05) must be <= the upper limit (-0.05)"),
        (
            with("/variables/1/limits", json!({"sizes": {"lower": "2 mm", "upper": "1 mm"}})),
            "row 2 `Insert`: the smallest size (2) must be <= the largest size (1)",
        ),
        (with("/variables/1/id", json!("housing")), "row 2 `Insert`: another one has the id `housing`"),
        (with("/variables/1/id", json!(" ")), "row 2 `Insert`: `id` must have 1 to 200 characters"),
        (with("/variables/1/name", json!("Housing span")), "row 2 `Housing span`: row 1 has the same name"),
        (with("/variables", json!([])), "`variables` must contain at least 1 variable"),
        (with("/variables", json!(many(257))), "`variables` accepts at most 256 items"),
        (with("/measures", json!([])), "`measures` must contain at least 1 measure"),
        (with("/measures/0/equation/linear", json!([])), "measure `Assembly gap`: the equation must have at least 1 row"),
        (
            with("/measures/0/equation/linear", json!(vec![json!({"variable": "insert", "factor": 1}); 257])),
            "measure `Assembly gap`: the equation accepts at most 256 rows",
        ),
        (
            with("/measures/0/requirement", json!({"lower": "1 mm", "upper": "0 mm"})),
            "measure `Assembly gap`: `requirement`: the lower limit (1) must be <= the upper limit (0)",
        ),
        (with("/measures/0/requirement", json!({})), "measure `Assembly gap`: `requirement`: give a lower limit, an upper limit or both"),
    ] {
        assert_eq!(refusal(&p), why, "{p}");
    }
    // The engine's own words and the expression reader's, which name the place.
    for (p, says) in [
        (with("/variables/1", json!({"id": "insert", "nominal": {"expression": "1 mm"}})), ["variables[1]", "limits"]),
        (with("/variables/1/nominal", json!({"expression": "width"})), ["row 2 `Insert`: `nominal`", "`width`"]),
        (with("/variables/1/nominal", json!({"expression": " "})), ["row 2 `Insert`: `nominal`", "must be a length"]),
        (with("/variables/1/nominal", json!({"expression": "1e999 mm"})), ["row 2 `Insert`", "nominal"]),
        (with("/measures/0/requirement", json!({"lower": "0 mm", "maximum": "1 mm"})), ["maximum", "unknown"]),
        (with("/measures/0/requirement/lower", json!("5 deg")), ["measure `Assembly gap`: `requirement.lower`", "angle"]),
    ] {
        let e = refusal(&p);
        assert!(says.iter().all(|s| e.contains(s)), "{e}");
    }
}
