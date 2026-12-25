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

/// The tracker's example of #36588: sigma 0.166667 mm, -0.1 to 0.9 mm, shares of 36 % and 64 %. The
/// worst case and `satisfied` are the same with and without processes.
#[test]
fn normal_processes_give_the_gap_a_spread() {
    let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
    let plain = run(&p);
    assert_eq!(plain["processes"], json!([]));
    assert!(plain["closing_dimensions"][0].get("spread").is_none(), "{plain:#}");
    p["variables"][0]["process"] = json!({"kind": "normal"});
    p["variables"][1]["process"] = json!({"kind": "normal", "sigma_level": 3});
    let r = run(&p);
    let d = &r["closing_dimensions"][0];
    for key in ["satisfied", "min", "max", "violations"] {
        assert_eq!(d[key], plain["closing_dimensions"][0][key], "{key}");
    }
    let spread = &d["spread"];
    near(&spread["sigma"], 1.0 / 6.0);
    near(&spread["min"], -0.1);
    near(&spread["max"], 0.9);
    near(&spread["variance_shares"][0]["share"], 0.36);
    near(&spread["variance_shares"][1]["share"], 0.64);
    assert_eq!(spread["failures"]["below_ppm"].as_f64().unwrap().round(), 8198.0);
    assert_eq!(spread["failures"]["above_ppm"].as_f64().unwrap().round(), 159.0);
    assert_eq!(r["processes"][1]["from_limits"], true);
}

#[test]
fn a_measured_process_is_used_as_given() {
    let mut p = gap(0.3, 0.4, json!({"min": 0}));
    p["variables"][0]["process"] = json!({"kind": "normal", "mean": 30.1, "sigma": 0.02});
    p["variables"][1]["process"] = json!({"kind": "bounded", "shape": "triangular", "min": 29.5, "max": 29.8});
    let r = run(&p);
    assert_eq!(r["processes"][0], json!({"variable": "Housing", "kind": "normal", "mean": 30.1, "sigma": 0.02, "from_limits": false}));
    let insert = &r["processes"][1];
    assert_eq!((&insert["kind"], &insert["min"], &insert["from_limits"]), (&json!("triangular"), &json!(29.5), &json!(false)));
    // 30.1 - 29.65; the triangle's half width over sqrt 6.
    let spread = &r["closing_dimensions"][0]["spread"];
    near(&spread["mean_min"], 0.45);
    near(&spread["sigma"], (0.02_f64.powi(2) + 0.15_f64.powi(2) / 6.0).sqrt());
    assert_eq!(spread["all_normal"], false);

    p["variables"][1]["process"] = json!({"kind": "limits_only"});
    let r = run(&p);
    assert_eq!(r["processes"].as_array().unwrap().len(), 1);
    assert_eq!(r["closing_dimensions"][0]["spread"]["limits_only"], json!(["Insert"]));

    for (process, why) in [
        (json!({"kind": "normal", "sigma": 0.1, "sigma_level": 3}), "give `sigma` or `sigma_level`, not both"),
        (json!({"kind": "normal", "sigma": -0.1}), "`sigma` must be finite and >= 0"),
        (json!({"kind": "bounded", "min": 2, "max": 1}), "`min` (2) must be <= `max` (1)"),
    ] {
        p["variables"][1]["process"] = process;
        assert_eq!(refusal(&p), format!("variables[1] (`Insert`): `process`: {why}"));
    }
    p["variables"][1]["process"] = json!({"kind": "normal", "sigm": 0.1});
    assert!(refusal(&p).contains("sigm"));
}

/// A - B of 0.02 and 0.01 (#36592): 0.022361 mm when independent, 0.017321 mm at 0.5. The worst case
/// and `satisfied` stay.
#[test]
fn a_shared_effect_changes_the_spread_and_not_the_worst_case() {
    let mut p = gap(0.06, 0.03, json!({"min": 0.35}));
    p["variables"][0]["process"] = json!({"kind": "normal", "sigma": 0.02});
    p["variables"][1]["process"] = json!({"kind": "normal", "sigma": 0.01});
    let alone = run(&p);
    near(&alone["closing_dimensions"][0]["spread"]["sigma"], 5e-4_f64.sqrt());
    p["shared_effects"] = json!([{"variables": ["Insert", " Housing "], "correlation": 0.5}]);
    let mut together = run(&p);
    let spread = &together["closing_dimensions"][0]["spread"];
    near(&spread["sigma"], 3e-4_f64.sqrt());
    near(&spread["variance_shares"][0]["share"], 1.0);
    near(&spread["variance_shares"][1]["share"], 0.0);
    together["closing_dimensions"][0]["spread"] = alone["closing_dimensions"][0]["spread"].clone();
    assert_eq!(together, alone);

    for (effects, why) in [
        (json!([{"variables": ["Housing", "Insrt"], "correlation": 0.5}]), "shared_effects[0]: variables[1]: the study has no variable `Insrt`"),
        (json!([{"variables": ["Housing", "Housing"], "correlation": 0.5}]), "shared_effects[0]: variables[1]: `Housing` is named twice"),
        (json!([{"variables": ["Housing", "Insert"], "correlation": 2}]), "shared_effects[0]: `correlation` must be from -1 to 1"),
        (json!(vec![json!({"variables": [], "correlation": 0}); 1025]), "`shared_effects` accepts at most 1024 items"),
    ] {
        p["shared_effects"] = effects;
        assert_eq!(refusal(&p), why);
    }
    p["shared_effects"] = json!([{"variables": ["Housing", "Insert"], "corelation": 0.5}]);
    assert!(refusal(&p).contains("corelation"));
}

/// Half widths of 0.3 and 0.4 at three sigma (#36609): 0.5, 0.6 and 0.7 mm to each side of 0.4 for shift
/// shares of 0, 0.5 and 1.
#[test]
fn a_shift_share_moves_the_range_towards_the_worst_case() {
    for (share, half) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
        let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
        for i in 0..2 {
            p["variables"][i]["process"] = json!({"kind": "normal", "shift_share": share});
        }
        let r = run(&p);
        let d = &r["closing_dimensions"][0];
        near(&d["spread"]["min"], 0.4 - half);
        near(&d["spread"]["max"], 0.4 + half);
        near(&d["min"], -0.3);
        if share == 0.0 {
            assert!(d["spread"].get("drift").is_none() && r["processes"][0].get("drift").is_none(), "{r:#}");
        } else {
            near(&d["spread"]["drift"], 0.7 * share);
            near(&r["processes"][0]["drift"], 0.3 * share);
        }
        p["variables"][1]["process"]["shift_share"] = json!(1.5);
        assert_eq!(refusal(&p), "variables[1] (`Insert`): `process`: `shift_share` must be from 0 to 1");
    }
    let mut p = gap(0.3, 0.4, json!({"min": 0}));
    p["variables"][0]["process"] = json!({"kind": "bounded", "shift_share": 0.5});
    assert!(refusal(&p).contains("shift_share"));
}

/// 0.5 mm widened by 1.5 is 0.75 mm. Nothing else in the reply changes.
#[test]
fn a_planning_factor_adds_an_allowance_and_changes_no_failure_rate() {
    let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
    p["planning_factor"] = json!(1.5);
    assert!(run(&p)["closing_dimensions"][0].get("planning").is_none(), "nothing says how the parts spread");
    for i in 0..2 {
        p["variables"][i]["process"] = json!({"kind": "normal"});
    }
    let mut planned = run(&p);
    let planning = planned["closing_dimensions"][0].as_object_mut().unwrap().remove("planning").unwrap();
    near(&planning["factor"], 1.5);
    near(&planning["allowance"], 0.75);
    near(&planning["min"], -0.35);
    near(&planning["max"], 1.15);
    p.as_object_mut().unwrap().remove("planning_factor");
    assert_eq!(planned, run(&p));
    for factor in [0.5, 11.0] {
        p["planning_factor"] = json!(factor);
        assert_eq!(refusal(&p), "`planning_factor` must be from 1 to 10");
    }
}
