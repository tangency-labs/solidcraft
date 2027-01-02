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
    assert_eq!(m["expected_outside"]["basis"], "estimate");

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

/// The gap of #36588 against 0 to 1 mm, with this process of the insert.
fn drifting(insert: Value) -> Value {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm", "upper": "1 mm"}));
    p["definition"]["variables"][1]["process"] = json!({"from_limits": insert});
    p
}

/// A drift of ±0.1 mm on the insert widens -0.1 to 0.9 into -0.2 to 1.0 and raises the share below 0 from
/// 0.8 % to at most 3.6 %. Shift shares of 0, 0.5 and 1 on both parts (#36609) reach 0.5, 0.6 and 0.7 mm.
#[test]
fn a_drift_widens_the_range_in_full() {
    let still = run(&drifting(json!({})));
    assert!(still["measures"][0]["prediction"].get("drift").is_none() && still["processes"][1].get("drift").is_none(), "{still:#}");
    near(&still["measures"][0]["prediction"]["effective_count"], 1.0 / 0.5392);
    let mut known = drifting(json!({}));
    known["definition"]["variables"][1]["process"] = json!({"normal": {"cp": 1, "drift": "0.1 mm"}});
    for p in [drifting(json!({"drift": "0.1 mm"})), known.clone()] {
        let r = run(&p);
        let prediction = &r["measures"][0]["prediction"];
        near(&prediction["range"]["lower"], -0.2);
        near(&prediction["range"]["upper"], 1.0);
        near(&prediction["drift"], 0.1);
        near(&r["processes"][1]["drift"], 0.1);
        let outside = |key: &str| prediction["expected_outside"][key].as_f64().unwrap().round();
        // 13 above 1 with the mean where 35,930 are below 0, and not the 1,350 of its other end.
        assert_eq!((outside("below_ppm"), outside("above_ppm"), outside("outside_ppm")), (35930.0, 1350.0, 35944.0));
        assert_eq!(prediction["all_normal"], false);
        for key in ["worst_case", "margins", "violations", "status"] {
            assert_eq!(r["measures"][0][key], still["measures"][0][key], "{key}");
        }
    }
    for (share, half) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
        let mut p = gap("0.3 mm", "0.4 mm", json!(null));
        p["definition"]["default_process"] = json!({"from_limits": {"shift_share": share}});
        let r = run(&p);
        near(&r["measures"][0]["prediction"]["range"]["lower"], 0.4 - half);
        near(&r["measures"][0]["prediction"]["range"]["upper"], 0.4 + half);
    }
    for (insert, why) in [
        (json!({"shift_share": 1.5}), "`process`: `shift_share` must be from 0 to 1"),
        (json!({"drift": "-0.1 mm"}), "`process`: `drift` must be finite and >= 0"),
        (json!({"drift": "0.1 mm", "shift_share": 0.5}), "`process`: give `drift` or `shift_share`, not both"),
        (json!({"shape": "uniform", "drift": "0.1 mm"}), "`process`: a drifting mean needs a normal process"),
        (json!({"drift": "0.1 deg"}), "`process.from_limits.drift`: "),
    ] {
        let said = refusal(&drifting(insert));
        assert!(said.starts_with(&format!("row 2 `Insert`: {why}")), "{said}, not {why}");
    }
    // Known production has no share of the limits to give.
    known["definition"]["variables"][1]["process"]["normal"]["shift_share"] = json!(0.5);
    assert!(refusal(&known).contains("shift_share"));
}

/// The same parts enter two measures. Combine each variable's signed factors before taking the magnitude.
#[test]
fn each_gap_reports_its_own_drift_and_residual_half_width() {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm", "upper": "1 mm"}));
    p["definition"]["default_process"] = json!({"from_limits": {"shift_share": 0.5}});
    p["definition"]["measures"].as_array_mut().unwrap().push(json!({
        "id": "second",
        "equation": {"linear": [
            {"variable": "housing", "factor": 0.1}, {"variable": "housing", "factor": 0.2},
            {"variable": "housing", "factor": -0.3}, {"variable": "insert", "factor": -2},
            {"variable": "insert", "factor": 0.5}
        ]}
    }));
    let plain = run(&p);
    p["definition"]["planning_factor"] = json!(1.5);
    let r = run(&p);
    let first = &r["measures"][0];
    let prediction = &first["prediction"];
    assert_eq!(prediction, &plain["measures"][0]["prediction"]);
    let rows = prediction["drift_contributions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["variable"], "housing");
    assert_eq!(rows[1]["variable"], "insert");
    near(&rows[0]["half_width"], 0.15);
    near(&rows[1]["half_width"], 0.20);
    near(&prediction["drift"], 0.35);
    near(&prediction["residual_half_width"], 0.25);
    assert_eq!(prediction["expected_outside"]["basis"], "upper_bound");
    near(&first["planning"]["allowance"], 0.375);
    near(&first["planning"]["extra_allowance"], 0.125);
    near(&first["planning"]["range"]["upper"], 1.125);
    near(&first["worst_case"]["upper"], 1.1);

    // Only the insert moves the second measure, by 1.5 times its own drift and spread.
    let second = &r["measures"][1]["prediction"];
    let rows = second["drift_contributions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["variable"], "insert");
    near(&rows[0]["half_width"], 0.3);
    near(&second["residual_half_width"], 0.3);
    assert!(second.get("expected_outside").is_none());
}

#[test]
fn a_size_known_only_by_its_limits_moves_the_mean_without_adding_drift() {
    let mut p = drifting(json!({}));
    p["definition"]["variables"][0]["process"] = json!("limits_only");
    let r = run(&p);
    let prediction = &r["measures"][0]["prediction"];
    assert_eq!(prediction["limits_only"], json!(["housing"]));
    assert!(prediction.get("drift_contributions").is_none());
    near(&prediction["mean"]["lower"], 0.1);
    near(&prediction["mean"]["upper"], 0.7);
    near(&prediction["residual_half_width"], 0.4);
    near(&prediction["range"]["lower"], -0.3);
    near(&prediction["range"]["upper"], 1.1);
    assert_eq!(prediction["expected_outside"]["basis"], "upper_bound");

    p["definition"]["variables"][1]["process"] = json!({"from_limits": {"shift_share": 1.0}});
    p["definition"]["planning_factor"] = json!(1.5);
    let r = run(&p);
    let m = &r["measures"][0];
    near(&m["prediction"]["drift"], 0.4);
    near(&m["prediction"]["residual_half_width"], 0.0);
    assert!(m["prediction"].get("effective_count").is_none());
    near(&m["planning"]["allowance"], 0.0);
    near(&m["planning"]["extra_allowance"], 0.0);
}

/// 0.5 mm widened by 1.5 is 0.75 mm, wider than the worst case. Nothing else in the reply changes.
#[test]
fn a_planning_factor_adds_an_allowance_and_changes_no_failure_rate() {
    let mut p = drifting(json!({}));
    let plain = run(&p);
    assert_eq!(plain["measures"][0]["prediction"]["expected_outside"]["basis"], "normal");
    near(&plain["measures"][0]["prediction"]["residual_half_width"], 0.5);
    p["definition"]["planning_factor"] = json!(1.5);
    let mut planned = run(&p);
    let planning = planned["measures"][0].as_object_mut().unwrap().remove("planning").unwrap();
    near(&planning["factor"], 1.5);
    near(&planning["allowance"], 0.75);
    near(&planning["extra_allowance"], 0.25);
    near(&planning["range"]["lower"], -0.35);
    near(&planning["range"]["upper"], 1.15);
    assert_eq!(planning["wider_than_worst_case"], true);
    assert_eq!(planned, plain);
    for factor in [0.5, 11.0] {
        p["definition"]["planning_factor"] = json!(factor);
        assert_eq!(refusal(&p), "`planning_factor` must be from 1 to 10");
    }
    let mut unknown = gap("0.3 mm", "0.4 mm", json!(null));
    unknown["definition"]["planning_factor"] = json!(1.5);
    unknown["definition"]["default_process"] = json!("limits_only");
    assert!(run(&unknown)["measures"][0].get("planning").is_none(), "nothing says how the parts spread");
}

#[test]
fn the_budget_keeps_the_method_and_centring_of_each_case() {
    for (share, half) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
        let mut p = gap("0.3 mm", "0.4 mm", json!(null));
        p["definition"]["default_process"] = json!({"from_limits":{"shift_share":share}});
        p["definition"]["planning_factor"] = json!(1.5);
        p["definition"]["planning_reason"] = json!("Bender margin for the first production run");
        let report = run(&p);
        let m = &report["measures"][0];
        let prediction = &m["prediction"];
        near(&m["worst_case"]["upper"], 1.1);
        near(&prediction["range"]["upper"], 0.4 + half);
        near(&prediction["range"]["lower"], 0.4 - half);
        near(&report["processes"][0]["sigma_level"], 3.0);
        near(&report["processes"][1]["shift_share"], share);
        assert_eq!(prediction["basis"], if share > 0.0 { "upper_bound" } else { "normal" });
        assert!(prediction.get("expected_outside").is_none());
        assert_eq!(m["planning"]["reason"], p["definition"]["planning_reason"]);
        assert_eq!(prediction["shared_sources"], false);
        if share == 1.0 {
            assert!(prediction.get("dominant").is_none() && prediction.get("effective_count").is_none());
        } else {
            assert_eq!(prediction["dominant"]["variable"], "insert");
            near(&prediction["dominant"]["share"], 0.64);
        }
    }
    let mut p = drifting(json!({"sigma_level":6}));
    p["definition"]["variables"][0]["process"] = json!("limits_only");
    let r = run(&p);
    near(&r["measures"][0]["prediction"]["residual_half_width"], 0.2);
    near(&r["measures"][0]["prediction"]["range"]["lower"], -0.1);
}

#[test]
fn random_drift_belongs_to_the_stated_spread_and_follows_the_signed_equation() {
    let mut p = drifting(json!({}));
    let still = run(&p);
    p["definition"]["shared_effects"] = json!([{
        "name":"Batch","random_drift":true,"std_dev":"0.1 mm",
        "acts_on":[{"variable":"housing","factor":1},{"variable":"insert","factor":1}]
    }]);
    let difference = run(&p);
    let r = &difference["measures"][0]["prediction"];
    assert_eq!(r["random_drifts"], json!(["Batch"]));
    assert_eq!(r["shared_sources"], true);
    near(&r["independent_std_dev"], 0.5 / 3.0);
    assert_eq!(r["basis"], "normal");
    assert!(r.get("drift").is_none());
    near(&r["variance_shares"][2]["share"], 0.0);
    near(&r["effective_count"], 1.0);
    // 0.3² + 0.4² - 2 × 0.3² at three sigma.
    near(&r["residual_half_width"], 0.07_f64.sqrt());
    assert_eq!(difference["measures"][0]["worst_case"], still["measures"][0]["worst_case"]);
    p["definition"]["shared_effects"][0]["acts_on"][1]["factor"] = json!(-1);
    let opposite = run(&p);
    let r = &opposite["measures"][0]["prediction"];
    near(&r["residual_half_width"], 0.43_f64.sqrt());
    near(&r["independent_std_dev"], 0.5 / 3.0);
    assert_eq!(r["dominant"]["shared_effect"], "Batch");
    near(&r["dominant"]["share"], 0.36 / 0.43);
    p["definition"]["variables"][1]["process"] = json!({"from_limits":{"drift":"0.1 mm"}});
    assert!(refusal(&p).contains("row 2 `Insert`: random drift"));
    p["definition"]["variables"][1]["process"] = json!({"normal":{"std_dev":"0.2 mm"}});
    p["definition"]["variables"][1]["centre"] = json!("overall");
    assert!(refusal(&p).contains("random drift"));
}

#[test]
fn long_term_shifts_are_opt_in_and_overall_data_is_not_shifted_twice() {
    let mut p = drifting(json!({}));
    let baseline = run(&p);
    for (centre, mean) in [("long_term_high", 0.2), ("long_term_low", 0.6)] {
        p["definition"]["variables"][1]["centre"] = json!(centre);
        let r = run(&p);
        assert_eq!(r["processes"][1]["centre"], centre);
        near(&r["measures"][0]["prediction"]["mean"]["lower"], mean);
        assert_eq!(r["measures"][0]["worst_case"], baseline["measures"][0]["worst_case"]);
    }
    p["definition"]["variables"][1]["process"] = json!({"normal":{"std_dev":"0.1 mm","mean_offset":"0.01 mm"}});
    assert!(refusal(&p).contains("long-term"));
    p["definition"]["variables"][1]["centre"] = json!("overall");
    near(&run(&p)["processes"][1]["mean"], 29.61);
    p["definition"]["variables"][1]["process"]["normal"]["drift"] = json!("10 um");
    assert!(refusal(&p).contains("overall"));
    for (factor, reason) in [(json!(null), "trial"), (json!(1.5), "  "), (json!(1.5), "a\nb")] {
        let mut p = drifting(json!({}));
        p["definition"]["planning_reason"] = json!(reason);
        p["definition"]["planning_factor"] = factor;
        assert!(refusal(&p).contains("planning_reason"));
    }
}
