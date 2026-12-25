//! `tolerance.study.evaluate` (#36586): the reply against hand-derived values, and what it refuses.

use serde_json::Value;
use solidcraft_derive::json;

fn run(p: &Value) -> Value {
    crate::session().execute("tolerance.study.evaluate", p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refusal(p: &Value) -> String {
    let e = crate::session().execute("tolerance.study.evaluate", p).unwrap_err().to_string();
    e.strip_prefix("invalid parameters for `tolerance.study.evaluate`: ").unwrap_or_else(|| panic!("{e}")).to_string()
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap() - want).abs() < 1e-12, "{v} is not {want}");
}

/// Housing 30 ±`housing` less insert 29.6 ±`insert`, checked against `requirement`.
fn gap(housing: f64, insert: f64, requirement: Value) -> Value {
    json!({
        "variables": [{"name": "Housing", "nominal": 30, "tolerance": housing}, {"name": "Insert", "nominal": 29.6, "tolerance": insert}],
        "closing_dimensions": [{
            "name": "Gap",
            "equation": {"kind": "linear", "terms": [{"variable": "Housing"}, {"variable": "Insert", "coefficient": -1}]},
            "requirement": requirement
        }]
    })
}

/// The example of #36586: 30 - 29.6 = 0.4, from 29.7 - 30 = -0.3 to 30.3 - 29.2 = 1.1.
#[test]
fn the_housing_and_insert_example_names_both_violated_limits() {
    let r = run(&gap(0.3, 0.4, json!({"min": 0, "max": 1})));
    assert_eq!(r["satisfied"], false);
    let d = &r["closing_dimensions"][0];
    assert_eq!((&d["name"], &d["satisfied"]), (&json!("Gap"), &json!(false)));
    near(&d["nominal"], 0.4);
    near(&d["min"], -0.3);
    near(&d["max"], 1.1);
    let violations = d["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 2, "{r:#}");
    // (limit, required, actual, by, [(variable, at, size, shift)])
    for (v, limit, required, actual, by, causes) in [
        (&violations[0], "min", 0.0, -0.3, 0.3, [("Insert", "upper", 30.0, -0.4), ("Housing", "lower", 29.7, -0.3)]),
        (&violations[1], "max", 1.0, 1.1, 0.1, [("Insert", "lower", 29.2, 0.4), ("Housing", "upper", 30.3, 0.3)]),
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

/// 30 ±0.2 less 29.6 ±0.2 leaves 0 to 0.8. The parts can just touch, which meets a minimum of 0
/// here; `inspect.tolerance_stack` calls the same parts binding and keeps doing so.
#[test]
fn parts_that_just_touch_meet_the_requirement() {
    let r = run(&gap(0.2, 0.2, json!({"min": 0, "max": 0.8})));
    assert_eq!(r["satisfied"], true, "{r:#}");
    assert_eq!(r["closing_dimensions"][0]["violations"], json!([]));
    assert_eq!(run(&gap(0.2, 0.2, json!({"min": 0.001})))["satisfied"], false);
}

/// One housing carries two gaps, one of them unchecked; a variable in both terms of a chain cancels.
#[test]
fn a_study_holds_several_closing_dimensions() {
    let terms = |list: Value| json!({"kind": "linear", "terms": list});
    let r = run(&json!({
        "variables": [
            {"name": "Housing", "nominal": 30, "plus": 0.5, "minus": 0},
            {"name": "Lid", "nominal": 2, "plus": -0.125, "minus": -0.25}
        ],
        "closing_dimensions": [
            {"name": "Depth", "equation": terms(json!([{"variable": "Housing"}, {"variable": "Lid", "coefficient": -2}]))},
            {
                "name": "Lid alone",
                "equation": terms(json!([{"variable": "Housing"}, {"variable": "Lid"}, {"variable": "Housing", "coefficient": -1}])),
                "requirement": {"max": 1.875}
            }
        ]
    }));
    assert_eq!(r["satisfied"], true);
    let [depth, lid] = r["closing_dimensions"].as_array().unwrap().as_slice() else { panic!("{r:#}") };
    // 30 - 4 = 26; from +0.25 (the lid's -0.125 twice) to 0.5 + 0.5.
    assert_eq!((&depth["nominal"], &depth["min"], &depth["max"]), (&json!(26.0), &json!(26.25), &json!(27.0)));
    assert!(depth.get("satisfied").is_none() && depth.get("requirement").is_none(), "{depth:#}");
    assert_eq!((&lid["nominal"], &lid["min"], &lid["max"]), (&json!(2.0), &json!(1.75), &json!(1.875)));
    assert_eq!(lid["satisfied"], true);
    assert_eq!(lid["contributions"][0], json!({"variable": "Housing", "sensitivity": 0.0, "to_min": 0.0, "to_max": 0.0}));
}

#[test]
fn a_refused_study_names_the_row_and_the_reason() {
    let base = gap(0.3, 0.4, json!({"min": 0}));
    let with = |pointer: &str, value: Value| {
        let mut p = base.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let term = |v: Value| with("/closing_dimensions/0/equation/terms/1", v);
    for (p, why) in [
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "tolerance": -0.1})),
            "variables[1] (`Insert`): `tolerance` must be finite and >= 0",
        ),
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "tolerance": 0.1, "plus": 0.1})),
            "variables[1] (`Insert`): give `tolerance` or `plus`/`minus`, not both",
        ),
        (
            with("/variables/1", json!({"name": "Insert", "nominal": 1, "plus": -0.05, "minus": 0.05})),
            "variables[1] (`Insert`): the lower limit (0.05) must be <= the upper limit (-0.05)",
        ),
        (with("/variables/1/name", json!(" Housing ")), "variables[1] (`Housing`): variables[0] has the same name"),
        (with("/variables", json!([])), "`variables` must contain at least 1 variable"),
        (with("/variables", json!(vec![json!({"name": "a", "nominal": 1}); 257])), "`variables` accepts at most 256 items"),
        (with("/closing_dimensions", json!([])), "`closing_dimensions` must contain at least 1 closing dimension"),
        (term(json!({"variable": "Insrt"})), "closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Insrt`"),
        (term(json!({"variable": "Insert", "coefficient": 0})), "closing_dimensions[0] (`Gap`): terms[1]: `coefficient` must be finite and non-zero"),
        (
            with("/closing_dimensions/0/equation/terms", json!(vec![json!({"variable": "Insert"}); 257])),
            "closing_dimensions[0] (`Gap`): `terms` accepts at most 256 items",
        ),
        (
            with("/closing_dimensions/0/requirement", json!({"min": 1, "max": 0})),
            "closing_dimensions[0] (`Gap`): `requirement`: `min` (1) must be <= `max` (0)",
        ),
        (with("/closing_dimensions/0/requirement", json!({})), "closing_dimensions[0] (`Gap`): `requirement`: give `min`, `max` or both"),
        (with("/variables/0/nominal", json!(1e308)), ""),
    ] {
        if why.is_empty() {
            // Large but finite: evaluated, not refused.
            assert!(run(&p)["satisfied"].is_boolean());
        } else {
            assert_eq!(refusal(&p), why, "{p}");
        }
    }
    // A misspelt limit is refused in every check mode: ignored, it would pass for a met requirement.
    let e = refusal(&with("/closing_dimensions/0/requirement", json!({"min": 0, "maximum": 1})));
    assert!(e.contains("maximum"), "{e}");
}

/// The tracker's example of #36588: 0.166667 mm, -0.1 to 0.9 mm, shares of 36 % and 64 %. That is
/// today's assumption, which the reply names, and Cp 1 says the same. No process changes the worst
/// case or `satisfied`.
#[test]
fn normal_processes_give_the_gap_a_spread() {
    let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
    let assumed = run(&p);
    assert_eq!((&assumed["processes"][1]["source"], &assumed["processes"][1]["from_limits"]), (&json!("default"), &json!(true)));
    p["default_process"] = json!({"kind": "normal", "cp": 1});
    p["variables"][1]["process"] = json!({"kind": "normal", "std_dev": 0.4 / 3.0});
    let given = run(&p);
    assert_eq!((&given["processes"][0]["source"], &given["processes"][1]["source"]), (&json!("study"), &json!("variable")));
    assert_eq!(given["processes"][0]["from_limits"], false);
    // Three sigma on each side.
    assert_eq!(given["processes"][0]["outside_limits"]["above_ppm"].as_f64().unwrap().round(), 1350.0);
    for r in [&assumed, &given] {
        let spread = &r["closing_dimensions"][0]["spread"];
        near(&spread["std_dev"], 1.0 / 6.0);
        near(&spread["min"], -0.1);
        near(&spread["max"], 0.9);
        near(&spread["variance_shares"][0]["share"], 0.36);
        near(&spread["variance_shares"][1]["share"], 0.64);
        assert_eq!(spread["failures"]["below_ppm"].as_f64().unwrap().round(), 8198.0);
        assert_eq!(spread["failures"]["above_ppm"].as_f64().unwrap().round(), 159.0);
    }
    p["default_process"] = json!({"kind": "limits_only"});
    p["variables"][1].as_object_mut().unwrap().remove("process");
    let bare = run(&p);
    assert!(bare["closing_dimensions"][0].get("spread").is_none(), "{bare:#}");
    assert_eq!(bare["processes"][0], json!({"variable": "Housing", "source": "study", "from_limits": false}));
    for key in ["satisfied", "min", "max", "violations"] {
        assert_eq!(bare["closing_dimensions"][0][key], assumed["closing_dimensions"][0][key], "{key}");
        assert_eq!(bare["closing_dimensions"][0][key], given["closing_dimensions"][0][key], "{key}");
    }
}

#[test]
fn a_known_process_is_used_as_given() {
    let mut p = gap(0.3, 0.4, json!({"min": 0}));
    p["variables"][0]["process"] = json!({"kind": "normal", "mean_offset": 0.1, "std_dev": 0.02});
    p["variables"][1]["process"] = json!({"kind": "bounded", "shape": "triangular", "lower": 29.5, "upper": 29.8});
    let r = run(&p);
    let (housing, insert) = (&r["processes"][0], &r["processes"][1]);
    near(&housing["mean"], 30.1);
    assert_eq!(housing["std_dev"], 0.02);
    assert_eq!((&insert["distribution"], &insert["lower"], &insert["upper"]), (&json!("triangular"), &json!(29.5), &json!(29.8)));
    assert!(insert.get("outside_limits").is_none(), "{insert}");
    // 30.1 - 29.65; the triangle's half width over sqrt 6.
    let spread = &r["closing_dimensions"][0]["spread"];
    near(&spread["mean_min"], 0.45);
    near(&spread["std_dev"], (0.02_f64.powi(2) + 0.15_f64.powi(2) / 6.0).sqrt());
    assert_eq!(spread["all_normal"], false);

    p["variables"][1]["process"] = json!({"kind": "limits_only"});
    assert_eq!(run(&p)["closing_dimensions"][0]["spread"]["limits_only"], json!(["Insert"]));

    for (process, why) in [
        (json!({"kind": "normal", "std_dev": 0.1, "cp": 1}), "give either `std_dev` or `cp`"),
        (json!({"kind": "normal"}), "give either `std_dev` or `cp`"),
        (json!({"kind": "normal", "std_dev": -0.1}), "`std_dev` must be finite and >= 0"),
        (json!({"kind": "bounded", "lower": 2, "upper": 1}), "`lower` (2) must be <= `upper` (1)"),
        (json!({"kind": "from_limits", "shape": "uniform", "sigma_level": 3}), "`sigma_level` is for the shape `normal`"),
    ] {
        p["variables"][1]["process"] = process;
        assert_eq!(refusal(&p), format!("variables[1] (`Insert`): `process`: {why}"));
    }
    p["variables"][1] = json!({"name": "Insert", "nominal": 29.6, "process": {"kind": "normal", "cp": 1}});
    assert!(refusal(&p).ends_with("`cp` needs a lower and an upper limit that differ: give `std_dev` instead"));
    p["variables"][1]["process"] = json!({"kind": "normal", "sigm": 0.1});
    assert!(refusal(&p).contains("sigm"));
}

/// Seats of 0.02 and 0.01 with a shared 0.01 (#36592): the difference is 0.017321 mm wide instead of
/// 0.022361. The effect has a row of its own, and the worst case and `satisfied` stay.
#[test]
fn a_shared_effect_changes_the_spread_and_not_the_worst_case() {
    let mut p = gap(0.06, 0.03, json!({"min": 0.35}));
    p["variables"][0]["process"] = json!({"kind": "normal", "std_dev": 0.02});
    p["variables"][1]["process"] = json!({"kind": "normal", "std_dev": 0.01});
    let alone = run(&p);
    near(&alone["closing_dimensions"][0]["spread"]["std_dev"], 5e-4_f64.sqrt());
    let clamping = |sigma: f64| json!([{"name": " Same clamping ", "std_dev": sigma, "acts_on": [{"variable": "Housing"}, {"variable": " Insert ", "factor": 1}]}]);
    p["shared_effects"] = clamping(0.01);
    let mut together = run(&p);
    let spread = &together["closing_dimensions"][0]["spread"];
    near(&spread["std_dev"], 3e-4_f64.sqrt());
    let shares = spread["variance_shares"].as_array().unwrap();
    assert_eq!(shares.len(), 3);
    assert_eq!(shares[2], json!({"shared_effect": "Same clamping", "share": 0.0}));
    near(&shares[0]["share"], 1.0);
    together["closing_dimensions"][0]["spread"] = alone["closing_dimensions"][0]["spread"].clone();
    assert_eq!(together, alone);

    // As a sum: 3e-4 of the housing's own and 4e-4 of the clamping make 7e-4.
    p["closing_dimensions"][0]["equation"]["terms"][1]["coefficient"] = json!(1);
    let sum = run(&p);
    let spread = &sum["closing_dimensions"][0]["spread"];
    near(&spread["std_dev"], 7e-4_f64.sqrt());
    near(&spread["variance_shares"][0]["share"], 3.0 / 7.0);
    near(&spread["variance_shares"][2]["share"], 4.0 / 7.0);

    let on = |acts_on: Value| json!([{"name": "Setup", "std_dev": 0.001, "acts_on": acts_on}]);
    for (effects, why) in [
        (
            clamping(0.011),
            "shared_effects[0] (`Same clamping`): acts_on[1]: the shared part of `Insert` is larger than its whole spread, which includes it: give the effect a smaller `std_dev` or `factor`",
        ),
        (on(json!([{"variable": "Insrt"}])), "shared_effects[0] (`Setup`): acts_on[0]: the study has no variable `Insrt`"),
        (on(json!([])), "shared_effects[0] (`Setup`): `acts_on` must name at least 1 variable"),
        (on(json!(vec![json!({"variable": "Insert"}); 257])), "shared_effects[0] (`Setup`): `acts_on` accepts at most 256 items"),
        (json!(vec![json!({"name": "a", "std_dev": 0, "acts_on": []}); 257]), "`variables` and `shared_effects` accept at most 256 items together"),
    ] {
        p["shared_effects"] = effects;
        assert_eq!(refusal(&p), why);
    }
    p["shared_effects"] = json!([{"name": "Setup", "stddev": 0.5, "acts_on": []}]);
    assert!(refusal(&p).contains("stddev"));
}

/// The gap of #36588 with both parts normal by their limits, and `more` in the insert's process.
fn drifting(more: &[(&str, f64)]) -> Value {
    let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
    for i in 0..2 {
        p["variables"][i]["process"] = json!({"kind": "from_limits"});
    }
    for (key, value) in more {
        p["variables"][1]["process"][*key] = json!(value);
    }
    p
}

/// A drift of ±0.1 mm on the insert widens -0.1 to 0.9 into -0.2 to 1.0 and raises the share below 0 from
/// 0.8 % to at most 3.6 %. Shift shares of 0, 0.5 and 1 on both parts (#36609) reach 0.5, 0.6 and 0.7 mm.
#[test]
fn a_drift_widens_the_range_in_full() {
    let still = run(&drifting(&[]));
    assert!(still["closing_dimensions"][0]["spread"].get("drift").is_none() && still["processes"][1].get("drift").is_none(), "{still:#}");
    let r = run(&drifting(&[("drift", 0.1)]));
    let spread = &r["closing_dimensions"][0]["spread"];
    near(&spread["min"], -0.2);
    near(&spread["max"], 1.0);
    near(&spread["drift"], 0.1);
    near(&r["processes"][1]["drift"], 0.1);
    assert_eq!(spread["failures"]["below_ppm"].as_f64().unwrap().round(), 35930.0);
    near(&r["closing_dimensions"][0]["min"], -0.3);
    for (share, half) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
        let mut p = drifting(&[("shift_share", share)]);
        p["variables"][0]["process"]["shift_share"] = json!(share);
        let r = run(&p);
        near(&r["closing_dimensions"][0]["spread"]["min"], 0.4 - half);
        near(&r["closing_dimensions"][0]["spread"]["max"], 0.4 + half);
    }
    for (more, why) in [
        (&[("shift_share", 1.5)][..], "`shift_share` must be from 0 to 1"),
        (&[("drift", -0.1)], "`drift` must be finite and >= 0"),
        (&[("drift", 0.1), ("shift_share", 0.5)], "give `drift` or `shift_share`, not both"),
    ] {
        assert_eq!(refusal(&drifting(more)), format!("variables[1] (`Insert`): `process`: {why}"));
    }
    // Known production has a drift in mm and no share of the limits.
    let mut known = drifting(&[]);
    known["variables"][1]["process"] = json!({"kind": "normal", "cp": 1, "drift": 0.1});
    near(&run(&known)["closing_dimensions"][0]["spread"]["max"], 1.0);
    known["variables"][1]["process"] = json!({"kind": "normal", "cp": 1, "shift_share": 0.5});
    assert!(refusal(&known).contains("shift_share"));
}

/// 0.5 mm widened by 1.5 is 0.75 mm, wider than the worst case. Nothing else in the reply changes.
#[test]
fn a_planning_factor_adds_an_allowance_and_changes_no_failure_rate() {
    let mut p = drifting(&[]);
    let plain = run(&p);
    p["planning_factor"] = json!(1.5);
    let mut planned = run(&p);
    let planning = planned["closing_dimensions"][0].as_object_mut().unwrap().remove("planning").unwrap();
    near(&planning["factor"], 1.5);
    near(&planning["allowance"], 0.75);
    near(&planning["min"], -0.35);
    near(&planning["max"], 1.15);
    assert_eq!(planning["wider_than_worst_case"], true);
    assert_eq!(planned, plain);
    for factor in [0.5, 11.0] {
        p["planning_factor"] = json!(factor);
        assert_eq!(refusal(&p), "`planning_factor` must be from 1 to 10");
    }
    let mut unknown = gap(0.3, 0.4, json!({"min": 0}));
    unknown["default_process"] = json!({"kind": "limits_only"});
    unknown["planning_factor"] = json!(1.5);
    assert!(run(&unknown)["closing_dimensions"][0].get("planning").is_none(), "nothing says how the parts spread");
}
