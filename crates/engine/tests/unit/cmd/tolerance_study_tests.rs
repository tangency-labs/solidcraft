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

/// The example of #36588: 0.166667 mm, -0.1 to 0.9 mm, shares of 36 % and 64 %. That is today's
/// assumption, which the reply names, and Cp 1 says the same. No process changes the worst case.
#[test]
fn normal_processes_predict_the_gap() {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm", "upper": "1 mm"}));
    let assumed = run(&p);
    let source = |r: &Value, i: usize| (r["processes"][i]["source"].clone(), r["processes"][i]["from_limits"].clone());
    assert_eq!(source(&assumed, 1), (json!("default"), json!(true)));
    p["definition"]["default_process"] = json!({"normal": {"cp": 1}});
    p["definition"]["variables"][1]["process"] = json!({"normal": {"std_dev": "0.4 mm / 3"}});
    let given = run(&p);
    assert_eq!((source(&given, 0), source(&given, 1)), ((json!("study"), json!(false)), (json!("variable"), json!(false))));
    // Three standard deviations on each side.
    assert_eq!(given["processes"][0]["outside_limits"]["above_ppm"].as_f64().unwrap().round(), 1350.0);
    for r in [&assumed, &given] {
        let m = &r["measures"][0]["prediction"];
        near(&m["std_dev"], 1.0 / 6.0);
        near(&m["range"]["lower"], -0.1);
        near(&m["range"]["upper"], 0.9);
        assert_eq!((&m["variance_shares"][0]["variable"], &m["variance_shares"][1]["variable"]), (&json!("housing"), &json!("insert")));
        near(&m["variance_shares"][0]["share"], 0.36);
        near(&m["variance_shares"][1]["share"], 0.64);
        assert_eq!(m["expected_outside"]["below_ppm"].as_f64().unwrap().round(), 8198.0);
        assert_eq!(m["expected_outside"]["above_ppm"].as_f64().unwrap().round(), 159.0);
    }
    p["definition"]["default_process"] = json!("limits_only");
    p["definition"]["variables"][1].as_object_mut().unwrap().remove("process");
    let bare = run(&p);
    assert!(bare["measures"][0].get("prediction").is_none(), "{bare:#}");
    assert_eq!(bare["processes"][0], json!({"variable": "housing", "name": "Housing span", "source": "study", "from_limits": false}));
    for r in [&assumed, &given] {
        for key in ["worst_case", "margins", "status", "violations"] {
            assert_eq!(bare["measures"][0][key], r["measures"][0][key], "{key}");
        }
    }
}

#[test]
fn a_known_process_is_used_as_given() {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm"}));
    let insert = |p: &mut Value, process: Value| p["definition"]["variables"][1]["process"] = process;
    p["definition"]["variables"][0]["process"] = json!({"normal": {"mean_offset": "0.1 mm", "std_dev": "20 um"}});
    insert(&mut p, json!({"bounded": {"shape": "triangular", "lower": "29.5 mm", "upper": "29.8 mm"}}));
    let r = run(&p);
    near(&r["processes"][0]["mean"], 30.1);
    near(&r["processes"][0]["std_dev"], 0.02);
    assert_eq!((&r["processes"][1]["distribution"], &r["processes"][1]["ends"]), (&json!("triangular"), &json!({"lower": 29.5, "upper": 29.8})));
    assert!(r["processes"][1].get("outside_limits").is_none(), "{r:#}");
    // 30.1 - 29.65; the triangle's half width over sqrt 6.
    let m = &r["measures"][0]["prediction"];
    near(&m["mean"]["lower"], 0.45);
    near(&m["std_dev"], (0.02_f64 * 0.02 + 0.15 * 0.15 / 6.0).sqrt());
    assert_eq!(m["all_normal"], false);

    // 30.1 - 29.6 = 0.5, moved in full by 0.4 to either side.
    insert(&mut p, json!("limits_only"));
    let m = run(&p)["measures"][0]["prediction"].clone();
    assert_eq!(m["limits_only"], json!(["insert"]));
    near(&m["mean"]["lower"], 0.1);
    near(&m["mean"]["upper"], 0.9);

    for (process, why) in [
        (json!({"normal": {"std_dev": "0.1 mm", "cp": 1}}), "`process`: give either `std_dev` or `cp`"),
        (json!({"normal": {}}), "`process`: give either `std_dev` or `cp`"),
        (json!({"normal": {"std_dev": "-0.1 mm"}}), "`process`: `std_dev` must be finite and >= 0"),
        (json!({"bounded": {"lower": "2 mm", "upper": "1 mm"}}), "`process`: `lower` (2) must be <= `upper` (1)"),
        (json!({"from_limits": {"shape": "uniform", "sigma_level": 3}}), "`process`: `sigma_level` is for the shape `normal`"),
    ] {
        insert(&mut p, process);
        assert_eq!(refusal(&p), format!("row 2 `Insert`: {why}"));
    }
    insert(&mut p, json!({"normal": {"std_dev": "1 deg"}}));
    let e = refusal(&p);
    assert!(e.starts_with("row 2 `Insert`: `process.normal.std_dev`: ") && e.contains("angle"), "{e}");
    insert(&mut p, json!({"normal": {"sigm": 0.1}}));
    assert!(refusal(&p).contains("sigm"));
    insert(&mut p, json!({"normal": {"cp": 1}}));
    p["definition"]["variables"][1]["limits"] = json!("exact");
    assert_eq!(refusal(&p), "row 2 `Insert`: `process`: `cp` needs a lower and an upper limit that differ: give `std_dev` instead");
    // The study's process is not for an exact size.
    p["definition"]["variables"][1].as_object_mut().unwrap().remove("process");
    p["definition"]["default_process"] = json!({"normal": {"cp": 1}});
    let exact = &run(&p)["processes"][1];
    assert_eq!((&exact["source"], &exact["std_dev"]), (&json!("default"), &json!(0.0)));
}

/// Seats of 0.02 and 0.01 with a shared 0.01 (#36592): the difference is 0.017321 mm wide instead of
/// 0.022361. The effect has a row of its own, and the worst case and `satisfied` stay.
#[test]
fn a_shared_effect_changes_the_spread_and_not_the_worst_case() {
    let mut p = gap("0.06 mm", "0.03 mm", json!({"lower": "0.35 mm"}));
    p["definition"]["variables"][0]["process"] = json!({"normal": {"std_dev": "0.02 mm"}});
    p["definition"]["variables"][1]["process"] = json!({"normal": {"std_dev": "10 um"}});
    let alone = run(&p);
    near(&alone["measures"][0]["prediction"]["std_dev"], 5e-4_f64.sqrt());
    let clamping = |std_dev: &str| {
        let acts_on = ["housing", "insert"].map(|id| json!({"variable": id, "factor": 1}));
        json!([{"name": "Same clamping", "std_dev": std_dev, "acts_on": acts_on}])
    };
    p["definition"]["shared_effects"] = clamping("0.01 mm");
    let mut together = run(&p);
    let prediction = &together["measures"][0]["prediction"];
    near(&prediction["std_dev"], 3e-4_f64.sqrt());
    let shares = prediction["variance_shares"].as_array().unwrap();
    assert_eq!(shares.len(), 3);
    assert_eq!(shares[2], json!({"shared_effect": "Same clamping", "share": 0.0}));
    near(&shares[0]["share"], 1.0);
    together["measures"][0]["prediction"] = alone["measures"][0]["prediction"].clone();
    assert_eq!(together, alone);

    // As a sum: 3e-4 of the housing's own and 4e-4 of the clamping make 7e-4.
    p["definition"]["measures"][0]["equation"]["linear"][1]["factor"] = json!(1);
    let sum = run(&p);
    let prediction = &sum["measures"][0]["prediction"];
    near(&prediction["std_dev"], 7e-4_f64.sqrt());
    near(&prediction["variance_shares"][0]["share"], 3.0 / 7.0);
    near(&prediction["variance_shares"][2]["share"], 4.0 / 7.0);

    let on = |acts_on: Value| json!([{"name": "Setup", "std_dev": "1 um", "acts_on": acts_on}]);
    for (effects, why) in [
        (
            clamping("0.011 mm"),
            "shared effect `Same clamping`: row 2: the shared part of `Insert` is larger than its whole spread, which includes it: give the effect a smaller `std_dev` or `factor`",
        ),
        (clamping("0.01 deg"), "shared effect `Same clamping`: `std_dev`: "),
        (on(json!([{"variable": "insrt", "factor": 1}])), "shared effect `Setup`, row 1: variable `insrt` is not defined in this study"),
        (on(json!([])), "shared effect `Setup`: `acts_on` must name at least 1 variable"),
        (on(json!(vec![json!({"variable": "insert", "factor": 1}); 257])), "shared effect `Setup`: `acts_on` accepts at most 256 rows"),
        (json!(vec![json!({"name": "a", "std_dev": "0", "acts_on": []}); 257]), "`shared_effects` accepts at most 256 items"),
    ] {
        p["definition"]["shared_effects"] = effects;
        let said = refusal(&p);
        assert!(said.starts_with(why), "{said}, not {why}");
    }
    p["definition"]["shared_effects"] = json!([{"name": "Setup", "sigma": "1 um", "acts_on": []}]);
    assert!(refusal(&p).contains("sigma"));
}

fn table_request(rho: f64) -> Value {
    let mut p = gap("0.06 mm", "0.03 mm", json!({"lower": "0 mm", "upper": "0.05 mm"}));
    let d = &mut p["definition"];
    // Equal nominal sizes do not make these the same piece.
    d["variables"][1]["nominal"] = d["variables"][0]["nominal"].clone();
    d["variables"][0]["process"] = json!({"normal": {"std_dev": "0.02 mm"}});
    d["variables"][1]["process"] = json!({"normal": {"std_dev": "10 um"}});
    d["correlation"] = json!({"source": "Fixture 1", "variables": ["insert", "housing"], "matrix": [[1.0, rho], [rho, 1.0]]});
    d["measures"].as_array_mut().unwrap().push(json!({
        "id": "sum", "equation": {"linear": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": 1}]}
    }));
    p
}

#[test]
fn the_table_changes_only_the_prediction_and_keeps_the_sign_of_each_pair() {
    let mut p = table_request(0.5);
    let mut joint = run(&p);
    assert_eq!(joint["correlation"], p["definition"]["correlation"]);
    p["definition"].as_object_mut().unwrap().remove("correlation");
    let independent = run(&p);
    near(&independent["measures"][0]["prediction"]["std_dev"], 5e-4_f64.sqrt());
    for (i, pair) in [(0, -0.0002), (1, 0.0002)] {
        let prediction = &joint["measures"][i]["prediction"];
        near(&prediction["std_dev"], (0.0005_f64 + pair).sqrt());
        assert_eq!(prediction["variance_shares"], json!([]));
        let terms = prediction["variance_terms"].as_array().unwrap();
        assert_eq!(terms.len(), 3);
        assert_eq!(terms[0]["variable"], "housing");
        assert_eq!(terms[1]["variable"], "insert");
        near(&terms[0]["contribution_mm2"], 0.0004);
        near(&terms[1]["contribution_mm2"], 0.0001);
        near(&terms[2]["contribution_mm2"], pair);
        let mut pair_ids = [terms[2]["variable"].as_str().unwrap(), terms[2]["other"].as_str().unwrap()];
        pair_ids.sort_unstable();
        assert_eq!(pair_ids, ["housing", "insert"]);
        joint["measures"][i]["prediction"] = independent["measures"][i]["prediction"].clone();
    }
    joint.as_object_mut().unwrap().remove("correlation");
    assert_eq!(joint, independent);
}

#[test]
fn singular_tables_cancel_or_double_the_spread() {
    for (rho, gap, sum) in [(1.0, 0.0, 0.04), (-1.0, 0.04, 0.0)] {
        let mut p = table_request(rho);
        p["definition"]["variables"][1]["process"] = p["definition"]["variables"][0]["process"].clone();
        let reply = run(&p);
        near(&reply["measures"][0]["prediction"]["std_dev"], gap);
        near(&reply["measures"][1]["prediction"]["std_dev"], sum);
        let sample = crate::session().execute("tolerance.study.simulate", &p).unwrap();
        let cancelled = if rho > 0.0 { 0 } else { 1 };
        near(&sample["measures"][cancelled]["values"]["std_dev"], 0.0);
    }
}

#[test]
fn a_seeded_run_has_the_predicted_covariance_in_either_row_order() {
    let mut p = table_request(0.5);
    p["seed"] = json!(42);
    p["trials"] = json!(10000);
    let simulate = |p: &Value| crate::session().execute("tolerance.study.simulate", p).unwrap();
    let trial = simulate(&p);
    let variance = |i: usize| trial["measures"][i]["values"]["std_dev"].as_f64().unwrap().powi(2);
    // The measures use the same pairs. Var(A+B) - Var(A-B) = 4 Cov(A,B).
    let covariance = (variance(1) - variance(0)) / 4.0;
    // Five standard errors of the unbiased estimates for joint normal draws.
    let df = 9999.0_f64;
    let se = ((0.0004 * 0.0001 + 0.0001 * 0.0001) / df).sqrt();
    assert!((covariance - 0.0001).abs() < 5.0 * se, "{covariance}");
    for (i, expected) in [(0, 0.0003), (1, 0.0007)] {
        assert!((variance(i) - expected).abs() < 5.0 * expected * (2.0 / df).sqrt());
    }
    p["definition"]["variables"].as_array_mut().unwrap().reverse();
    p["definition"]["correlation"]["variables"].as_array_mut().unwrap().reverse();
    assert_eq!(simulate(&p)["measures"], trial["measures"]);
}

#[test]
fn both_commands_refuse_inconsistent_or_unsupported_tables() {
    let check = |p: &Value, message: &str| {
        for cmd in ["tolerance.study.evaluate", "tolerance.study.simulate"] {
            let why = crate::session().execute(cmd, p).unwrap_err().to_string();
            assert!(why.contains("correlation") && why.contains(message), "{why}");
        }
    };
    for (matrix, why) in [
        (json!([[1.0, 0.1], [0.2, 1.0]]), "symmetric"),
        (json!([[1.0, 0.0], [0.0, 0.99]]), "diagonal"),
        (json!([[1, 1.01], [1.01, 1]]), "row 1, column 2"),
        (json!([[1], [0, 1]]), "square"),
    ] {
        let mut p = table_request(0.5);
        p["definition"]["correlation"]["matrix"] = matrix;
        check(&p, why);
    }
    let mut p = table_request(0.5);
    p["definition"]["correlation"]["variables"][0] = json!("lost");
    check(&p, "lost");
    p["definition"]["correlation"]["variables"][0] = json!("housing");
    check(&p, "twice");
    let mut p = table_request(0.5);
    p["definition"]["variables"][0]["process"] = json!({"from_limits": {"shape": "uniform"}});
    check(&p, "normal");
    let mut p = table_request(0.5);
    p["definition"]["shared_effects"] = json!([{"name":"Tool", "std_dev":"1 um", "acts_on":[{"variable":"insert", "factor":1}]}]);
    check(&p, "shared_effects");
    let mut p = table_request(0.5);
    p["definition"]["correlation"]["source"] = json!(" ");
    check(&p, "source");
    let mut p = table_request(-0.9);
    p["definition"]["variables"].as_array_mut().unwrap().push(size("pin", "30 mm", deviations("-0.06 mm", "0.06 mm")));
    let table = &mut p["definition"]["correlation"];
    table["variables"] = json!(["insert", "housing", "pin"]);
    table["matrix"] = json!([[1, -0.9, -0.9], [-0.9, 1, -0.9], [-0.9, -0.9, 1]]);
    check(&p, "positive semidefinite");
}

#[test]
fn the_table_follows_ids_even_when_one_member_is_absent_from_the_measure() {
    let mut p = table_request(0.5);
    let d = &mut p["definition"];
    d["variables"].as_array_mut().unwrap().push(size("pin", "30 mm", deviations("-0.06 mm", "0.06 mm")));
    // The pin is a member of the joint process but enters neither measure.
    d["correlation"]["variables"] = json!(["pin", "insert", "housing"]);
    d["correlation"]["matrix"] = json!([[1, -0.25, 0.125], [-0.25, 1, 0.5], [0.125, 0.5, 1]]);
    let first = run(&p);
    near(&first["measures"][0]["prediction"]["std_dev"], 3e-4_f64.sqrt());
    let simulate = |p: &Value| crate::session().execute("tolerance.study.simulate", p).unwrap();
    let before = simulate(&p);
    p["definition"]["correlation"]["variables"] = json!(["insert", "housing", "pin"]);
    p["definition"]["correlation"]["matrix"] = json!([[1, 0.5, -0.25], [0.5, 1, 0.125], [-0.25, 0.125, 1]]);
    assert_eq!(run(&p)["measures"], first["measures"]);
    assert_eq!(simulate(&p)["measures"], before["measures"]);
}
