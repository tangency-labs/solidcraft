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

/// 0.5 mm widened by 1.5 is 0.75 mm, wider than the worst case. Nothing else in the reply changes.
#[test]
fn a_planning_factor_adds_an_allowance_and_changes_no_failure_rate() {
    let mut p = drifting(json!({}));
    let plain = run(&p);
    p["definition"]["planning_factor"] = json!(1.5);
    let mut planned = run(&p);
    let planning = planned["measures"][0].as_object_mut().unwrap().remove("planning").unwrap();
    near(&planning["factor"], 1.5);
    near(&planning["allowance"], 0.75);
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

fn with_readings(csv: &str) -> Value {
    let mut p = study(json!([size("pin", "10 mm", deviations("-0.1 mm", "0.1 mm"))]), &[("pin", 1.0)], json!({"lower": "9 mm", "upper": "11 mm"}));
    p["measurement_preview"] = json!({"variable": "pin", "column": "d", "unit": "mm", "kind": "size", "csv": csv});
    p
}

#[test]
fn measured_sizes_are_a_preview_only() {
    let mut p = with_readings("\u{feff}lot,d\r\n\"A,1\",9\r\nB,10\r\nC,\"11\"\r\n");
    p["measurement_preview"]["source"] = json!("pins.csv");
    let mut r = run(&p);
    let preview = r.as_object_mut().unwrap().remove("measurement_preview").unwrap();
    assert_eq!(preview["variable"], "pin");
    assert_eq!(preview["source"], "pins.csv");
    assert_eq!(preview["count"], 3);
    assert_eq!(preview["accepted"][0], json!({"line": 2, "size_mm": 9.0}));
    assert_eq!(preview["accepted"][2]["size_mm"], 11.0);
    assert_eq!(preview["rejected"], json!([]));
    near(&preview["mean_mm"], 10.0);
    near(&preview["population_variance_mm2"], 2.0 / 3.0);
    near(&preview["sample_variance_mm2"], 1.0);
    p.as_object_mut().unwrap().remove("measurement_preview");
    assert_eq!(r, run(&p));
}

#[test]
fn deviations_use_the_named_variable_once_and_count_physical_lines() {
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    p["measurement_preview"] = json!({
        "variable": "insert", "column": "delta", "unit": "um", "kind": "deviation",
        "csv": "id;delta\nA;-10\nB;\nC;NaN\nD;bad\nE;1;2\nF;10"
    });
    let r = run(&p);
    let m = &r["measurement_preview"];
    assert_eq!(m["count"], 2);
    assert_eq!(m["unit"], "um");
    assert_eq!(m["kind"], "deviation");
    near(&m["accepted"][0]["size_mm"], 29.59);
    near(&m["accepted"][1]["size_mm"], 29.61);
    assert_eq!(m["accepted"][1]["line"], 7);
    near(&m["mean_mm"], 29.6);
    near(&m["population_variance_mm2"], 0.0001);
    near(&m["sample_variance_mm2"], 0.0002);
    let rejected = m["rejected"].as_array().unwrap();
    assert_eq!(rejected.len(), 4);
    for (i, row) in rejected.iter().enumerate() {
        assert_eq!(row["line"], i + 3);
        assert!(!row["reason"].as_str().unwrap().is_empty());
    }
}

#[test]
fn one_measurement_has_no_sample_variance() {
    let mut p = with_readings("d\n1");
    p["measurement_preview"]["unit"] = json!("in");
    let r = run(&p);
    let m = &r["measurement_preview"];
    near(&m["mean_mm"], 25.4);
    near(&m["population_variance_mm2"], 0.0);
    assert!(m.get("sample_variance_mm2").is_none());
    let r = run(&with_readings("d\n10\n10"));
    near(&r["measurement_preview"]["sample_variance_mm2"], 0.0);
}

#[test]
fn refuse_an_unusable_measurement_preview() {
    for (field, value) in [
        ("variable", "missing"),
        ("unit", "deg"),
        ("unit", ""),
        ("kind", "automatic"),
        ("column", "other"),
        ("source", "folder/pins.csv"),
        ("csv", "d,d\n1,2"),
        ("csv", "d\n"),
        ("csv", "d\nNaN\ninf\n=1+2"),
        ("csv", "d\n\"10\n11"),
        ("csv", "d\n1e200\n-1e200"),
    ] {
        let mut p = with_readings("d\n10");
        p["measurement_preview"][field] = json!(value);
        assert!(!refusal(&p).is_empty(), "{field} {value}");
    }
    for csv in [format!("d\n{}", "1\n".repeat(4097)), format!("d\n{}", "1".repeat(262144))] {
        assert!(!refusal(&with_readings(&csv)).is_empty());
    }
}

#[test]
fn measured_sizes_keep_a_small_residual_and_refuse_underflow() {
    let r = run(&with_readings("d\n1e16\n1\n-1e16\n1e-900"));
    let m = &r["measurement_preview"];
    near(&m["mean_mm"], 1.0 / 3.0);
    assert_eq!(m["rejected"][0]["line"], 5);
    let r = run(&with_readings("d\n-1e154\n0\n1e154"));
    let v = r["measurement_preview"]["sample_variance_mm2"].as_f64().unwrap();
    assert!((v / 1e308 - 1.0).abs() < 1e-12);
}

fn production(model: Value) -> Value {
    let mut p = study(json!([size("d", "10 mm", deviations("-0.3 mm", "0.3 mm"))]), &[("d", 1.0)], json!({"lower":"0 mm"}));
    p["definition"]["variables"][0]["process"] = json!({"production":model});
    p
}

#[test]
fn part_capability_and_a_physical_override_leave_the_drawing_alone() {
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    p["definition"]["default_process"] = json!({"normal":{"cp":2}});
    p["definition"]["parts"] = json!([{"id":"turned","process":{"normal":{"cp":1,"mean_offset":"0.1 mm"}}}]);
    p["definition"]["variables"][0]["part"] = json!("turned");
    let r = run(&p);
    let first = &r["processes"][0];
    assert_eq!(first["source"], "part");
    near(&first["std_dev"], 0.1);
    near(&first["production"]["assumed_cp"], 1.0);
    near(&first["production"]["implied_cpk"], 2.0 / 3.0);
    near(&first["production"]["mean_offset_mm"], 0.1);
    assert_eq!(r["processes"][1]["source"], "study");
    p["definition"]["variables"][0]["process"] = json!({"normal":{"std_dev":"0 mm"}});
    let changed = run(&p);
    assert_eq!(changed["processes"][0]["source"], "variable");
    assert_eq!(changed["processes"][0]["production"]["plot"]["model"], json!([1.0]));
    assert_eq!(r["measures"][0]["worst_case"], changed["measures"][0]["worst_case"]);
    assert_ne!(r["measures"][0]["prediction"]["mean"], changed["measures"][0]["prediction"]["mean"]);
    p["definition"]["variables"][0]["part"] = json!("missing");
    assert!(refusal(&p).contains("unknown part"));
}

#[test]
fn measured_and_fitted_are_separate_and_draw_from_the_selected_law() {
    let data = json!({"variable":"d","csv":"a,d\nx,9\ny,10\nz,11\nw,bad","column":"d","unit":"mm","kind":"size","source":"Run 7"});
    let mut p = production(json!({"empirical":data}));
    let r = run(&p);
    let m = &r["processes"][0];
    near(&m["mean"], 10.0);
    near(&m["std_dev"], (2.0_f64 / 3.0).sqrt());
    let info = &m["production"];
    assert_eq!(info["observations"]["source"], "Run 7");
    assert_eq!(info["observations"]["rejected"][0]["line"], 5);
    near(&info["observations"]["sample_variance_mm2"], 1.0);
    assert_eq!(info["quantiles_mm"], json!([9.0, 10.0, 11.0]));
    assert!(info["plot"].get("actual").is_none());
    p["trials"] = json!(4096);
    p["seed"] = json!(586);
    let simulation = crate::session().execute("tolerance.study.simulate", &p).unwrap();
    let values = &simulation["measures"][0]["values"];
    near(&values["min"], 9.0);
    near(&values["max"], 11.0);
    near(&values["p50"], 10.0);
    let fitted = run(&production(json!({"fit_normal":data})));
    let fit = &fitted["processes"][0]["production"];
    assert_ne!(fit["plot"]["actual"], fit["plot"]["model"]);
    near(&fit["mean_standard_error_mm"], 1.0 / 3.0_f64.sqrt());
    assert_eq!(r["measures"][0]["worst_case"], fitted["measures"][0]["worst_case"]);
}

#[test]
fn refuse_an_unphysical_or_incomplete_law() {
    for model in [
        json!({"triangle":{"lower":"9","mode":"12","upper":"11"}}),
        json!({"histogram":{"breaks":["1","2"],"weights":[-1]}}),
        json!({"rayleigh":{"component_std_dev":"1 mm"}}),
        json!({"folded_normal":{"component_std_dev":"1 mm","component_mean":"0"}}),
        json!({"inspected_normal":{"lower":"0","upper":"1","mean":"4","std_dev":"0"}}),
        json!({"empirical":{"variable":"x","csv":"d\n10","column":"d","unit":"mm","kind":"size"}}),
    ] {
        assert!(refusal(&production(model)).contains("production"));
    }
    let mut p = production(json!({"rayleigh":{"component_std_dev":"1 mm"}}));
    p["definition"]["variables"][0]["quantity"] = json!("magnitude");
    near(&run(&p)["processes"][0]["mean"], 1.253_314_137_315_500_1);
    p["definition"]["variables"][0]["process"] = json!({"normal":{"cp":1}});
    p["definition"]["variables"][0]["limits"] = json!({"sizes":{"lower":"9.7 mm"}});
    assert!(refusal(&p).contains("upper"));
}

fn assemblies() -> Value {
    let reading =
        |a: &str, c: &str, x: f64| json!({"assembly":a,"component":c,"operation":"finish","revision":"R","report":"r1","acquisition":c,"value":x});
    json!({"policy":"paired","unit":"mm","operation":"finish","revision":"R",
        "links":[{"assembly":"A","bore":"b1","pin":"p1"},{"assembly":"B","bore":"b2","pin":"p2"}],
        "bores":[reading("A","b1",20.010),reading("B","b2",20.050)],
        "pins":[reading("B","p2",20.040),reading("A","p1",20.000)]})
}

#[test]
fn draw_complete_matings_and_reopen_the_same_population() {
    let mut data = assemblies();
    let mut p = production(json!({"mating":data}));
    let paired = run(&p);
    let row = &paired["processes"][0];
    near(&row["mean"], 0.01);
    near(&row["std_dev"], 0.0);
    let pop = &row["production"]["population"];
    assert_eq!(pop["eligible"], json!(["A", "B"]));
    for pair in pop["pairs"].as_array().unwrap() {
        near(&pair["clearance_mm"], 0.01);
        near(&pair["weight"], 0.5);
    }
    p["trials"] = json!(2000);
    p["seed"] = json!(77);
    let trial = |p: &Value| crate::session().execute("tolerance.study.simulate", p).unwrap();
    let result = trial(&p);
    assert_eq!(result, trial(&serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap()));
    near(&result["measures"][0]["values"]["min"], 0.01);
    near(&result["measures"][0]["values"]["max"], 0.01);
    data["pins"].as_array_mut().unwrap().reverse();
    data["policy"] = json!("independent");
    let other = run(&production(json!({"mating":data})));
    let independent = &other["processes"][0];
    near(&independent["mean"], 0.01);
    let pop = &independent["production"]["population"];
    assert_eq!(pop["pairs"].as_array().unwrap().len(), 4);
    near(&pop["interference"], 0.25);
    near(&other["measures"][0]["prediction"]["expected_outside"]["below_ppm"], 250_000.0);
    near(&pop["pairs"][1]["clearance_mm"], -0.03);
    assert_eq!(other["measures"][0]["worst_case"], paired["measures"][0]["worst_case"]);
}

#[test]
fn mating_preview_excludes_unlinked_readings_on_either_side_without_changing_the_pairs() {
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    p["mating_preview"] = assemblies();
    let before = run(&p);
    for (side, id) in [("bores", "spare-bore"), ("pins", "spare-pin")] {
        let rows = p["mating_preview"][side].as_array_mut().unwrap();
        let mut extra = rows[0].clone();
        extra["component"] = json!(id);
        extra["acquisition"] = json!(id);
        rows.push(extra);
    }
    let report = &run(&p)["mating_preview"];
    assert_eq!(report["pairs"], before["mating_preview"]["pairs"]);
    assert_eq!(report["excluded"], json!(["r1/spare-bore: unlinked component", "r1/spare-pin: unlinked component"]));
}

#[test]
fn mating_preview_distinguishes_a_slash_in_the_report_from_one_in_the_acquisition() {
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    let mut data = assemblies();
    for (row, (report, acquisition)) in data["bores"].as_array_mut().unwrap().iter_mut().zip([("r/a", "b"), ("r", "a/b")]) {
        row["report"] = json!(report);
        row["acquisition"] = json!(acquisition);
    }
    p["mating_preview"] = data;
    let report = &run(&p)["mating_preview"];
    assert_eq!(report["pairs"][0]["bore"], "r%2Fa/b");
    assert_eq!(report["pairs"][1]["bore"], "r/a%2Fb");
    assert_eq!(report["excluded"], json!([]));
}

#[test]
fn mating_preview_accounts_for_each_acquisition() {
    let mut data = assemblies();
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    let bores = data["bores"].as_array_mut().unwrap();
    bores[0]["report"] = json!("r/a");
    bores[0]["acquisition"] = json!("b");
    let mut repeat = bores[0].clone();
    repeat["report"] = json!("r");
    repeat["acquisition"] = json!("a/b");
    bores.push(repeat);
    let mut extra = bores[0].clone();
    extra["component"] = json!("b3");
    extra["report"] = json!("r%2Fa");
    bores.push(extra);
    data["pins"].as_array_mut().unwrap().remove(0);
    p["mating_preview"] = data;
    let report = &run(&p)["mating_preview"];
    assert_eq!(report["eligible"], json!(["A"]));
    assert_eq!(report["pairs"][0]["bore"], "r/a%2Fb");
    assert_eq!(report["pairs"][0]["weight"], 1.0);
    assert_eq!(report["excluded"], json!(["B: missing bore or pin", "r%252Fa/b: unlinked component", "r%2Fa/b: repeat", "r1/b2: missing partner"]));
}

#[test]
fn mating_preview_rejects_underflow_of_readings_and_differences() {
    let mut p = gap("0.3 mm", "0.4 mm", json!(null));
    let mut data = assemblies();
    data["unit"] = json!("nm");
    // In the second case both readings survive conversion, but their difference does not.
    for (bore, pin, field) in [(1e-318, 2e-318, "reading"), (1e-317, 1.1e-317, "clearance")] {
        data["bores"][0]["value"] = json!(bore);
        data["pins"][1]["value"] = json!(pin);
        p["mating_preview"] = data.clone();
        let error = refusal(&p);
        assert!(error.contains(field) && error.contains("too small"), "{error}");
    }
    data["pins"][1]["value"] = data["bores"][0]["value"].clone();
    p["mating_preview"] = data;
    assert_eq!(run(&p)["mating_preview"]["pairs"][0]["clearance_mm"], 0.0);
}

#[test]
fn audit_swaps_replays_repeats_and_missing_members_before_use() {
    let inspect = |data: &Value| {
        let mut p = gap("0.3 mm", "0.4 mm", json!(null));
        p["mating_preview"] = data.clone();
        run(&p)["mating_preview"].clone()
    };
    let mut csv = assemblies();
    csv["pins"] = json!({"csv":"report,acquisition,assembly,component,operation,revision,size\nr1,p1,A,p1,finish,R,20.000\nr1,p2,B,p2,finish,R,20.040","column":"size"});
    assert_eq!(inspect(&csv), inspect(&assemblies()));
    let mut swapped = assemblies();
    swapped["links"][0]["pin"] = json!("p2");
    swapped["links"][1]["pin"] = json!("p1");
    let report = inspect(&swapped);
    near(&report["pairs"][0]["clearance_mm"], -0.03);
    near(&report["pairs"][1]["clearance_mm"], 0.05);
    assert_eq!(report["eligible"], json!([]));
    assert!(refusal(&production(json!({"mating":swapped}))).contains("broken membership"));
    let mut data = assemblies();
    let pins = data["pins"].as_array_mut().unwrap();
    pins.push(pins[1].clone());
    let mut repeat = pins[1].clone();
    repeat["acquisition"] = json!("repeat");
    repeat["value"] = json!(21.0);
    pins.push(repeat);
    let repeated = inspect(&data);
    assert_eq!(repeated["excluded"].as_array().unwrap().len(), 2);
    assert_eq!(repeated["pairs"], inspect(&assemblies())["pairs"]);
    data["pins"].as_array_mut().unwrap().remove(0);
    let missing = inspect(&data);
    assert_eq!(missing["eligible"], json!(["A"]));
    near(&missing["pairs"][0]["weight"], 1.0);
    assert_eq!(missing["pairs"].as_array().unwrap().len(), 1);
    data["pins"][0]["operation"] = json!("rough");
    let mut conflicting = gap("0.3 mm", "0.4 mm", json!(null));
    conflicting["mating_preview"] = data;
    assert!(refusal(&conflicting).contains("conflicting replay"));

    let mut data = assemblies();
    data["pins"][0]["operation"] = json!("rough");
    assert!(inspect(&data)["excluded"].to_string().contains("wrong revision or operation"));
}
