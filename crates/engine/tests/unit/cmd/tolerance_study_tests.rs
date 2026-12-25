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
    assert_eq!(
        lid["contributions"][0],
        json!({"variable": "Housing", "sensitivity": 0.0, "to_min": 0.0, "to_max": 0.0, "at_min": 30.0, "at_max": 30.5})
    );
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

/// Closing dimensions read at the end of one chain, as `(name, read, requirement)`.
fn chain(variables: Value, plane: Value, steps: &Value, dimensions: &[(&str, Value, Value)]) -> Value {
    let dimensions: Vec<Value> = dimensions
        .iter()
        .map(|(name, read, requirement)| {
            json!({"name": name, "equation": {"kind": "chain", "plane": plane, "steps": steps, "read": read}, "requirement": requirement})
        })
        .collect();
    json!({"variables": variables, "closing_dimensions": dimensions})
}

fn close(v: &Value, want: f64, within: f64) {
    assert!((v.as_f64().unwrap() - want).abs() < within, "{v} is not {want}");
}

/// The example of #36601: 3 ±0.1 and 4 ±0.1 mm joined at 90 ±1°. The end is (3, 4), 5 mm away, and
/// moves by 0.6 and 0.8 mm per mm and -2.4 mm per radian. The free ends are 4.819256 mm (short arms,
/// 91°) to 5.183015 mm (long arms, 89°) apart; the straight-line estimate is 5 ±0.181888.
#[test]
fn two_arms_at_a_right_angle_reply_as_the_concept_shows() {
    let variables = json!([
        {"name": "arm_1", "nominal": 3, "tolerance": 0.1},
        {"name": "knee", "nominal": 90, "unit": "deg", "tolerance": 1},
        {"name": "arm_2", "nominal": 4, "tolerance": 0.1}
    ]);
    let steps =
        json!([{"move": {"x": {"variable": "arm_1"}}}, {"turn": {"about": "z", "by": {"variable": "knee"}}}, {"move": {"x": {"variable": "arm_2"}}}]);
    let read = [
        ("x", json!({"along": [1, 0, 0]}), json!(null)),
        ("y", json!({"along": [0, 1, 0]}), json!(null)),
        ("Met", json!("distance"), json!({"max": 5.2})),
        ("Narrowly met", json!("distance"), json!({"max": 5.1833})),
        ("Violated", json!("distance"), json!({"max": 5.18})),
    ];
    let r = run(&chain(variables, json!("xy"), &steps, &read));
    let [x, y, met, narrowly, violated] = r["closing_dimensions"].as_array().unwrap().as_slice() else { panic!("{r:#}") };
    near(&x["nominal"], 3.0);
    near(&y["nominal"], 4.0);
    near(&met["nominal"], 5.0);
    for (c, want) in met["contributions"].as_array().unwrap().iter().zip([0.6, -2.4, 0.8]) {
        near(&c["sensitivity"], want);
    }
    for found in [met, &met["found"]] {
        close(&found["min"], 4.819_256, 1e-6);
        close(&found["max"], 5.183_015, 1e-6);
    }
    assert!(met["found"]["max"].as_f64() <= met["max"].as_f64() && met["found"]["min"].as_f64() >= met["min"].as_f64());
    close(&met["linear_estimate"]["min"], 4.818_112, 1e-6);
    close(&met["linear_estimate"]["max"], 5.181_888, 1e-6);
    // 5 - 0.6 * 3 - 0.8 * 4 + 2.4 * pi / 2
    close(&met["linear_estimate"]["constant"], 1.2 * std::f64::consts::PI, 1e-11);
    assert_eq!((&met["satisfied"], &narrowly["satisfied"], &violated["satisfied"]), (&json!(true), &json!(true), &json!(false)));
    close(&violated["violations"][0]["by"], 0.003_015, 1e-6);
    let causes = violated["violations"][0]["causes"].as_array().unwrap();
    let knee = causes.iter().find(|c| c["variable"] == "knee").unwrap();
    assert_eq!((causes.len(), &knee["at"], &knee["size"]), (3, &json!("lower"), &json!(89.0)));
}

/// 100 mm turning by ±1° (#36600): x = 100 cos a is highest at 0°, between the limits, and
/// y = 100 sin a runs to ±1.7452406437 mm at them.
#[test]
fn a_turning_link_reports_the_extreme_between_its_limits() {
    let variables = json!([{"name": "Turn", "nominal": 0, "tolerance": 1, "unit": "deg"}]);
    let steps = json!([{"turn": {"about": "z", "by": {"variable": "Turn"}}}, {"move": {"x": 100}}]);
    let read = [("x", json!({"along": [1, 0, 0]}), json!({"max": 99.99})), ("y", json!({"along": [0, 1, 0]}), json!({"min": -1.745, "max": 1.746}))];
    let r = run(&chain(variables, json!("xy"), &steps, &read));
    let (x, y) = (&r["closing_dimensions"][0], &r["closing_dimensions"][1]);
    close(&x["max"], 100.0, 1e-11);
    close(&x["min"], 99.984_769_515_639_12, 1e-11);
    assert_eq!((&x["contributions"][0]["at_max"], &x["satisfied"]), (&json!(0.0), &json!(false)));
    close(&x["violations"][0]["by"], 0.01, 1e-11);
    close(&y["min"], -1.745_240_643_728_351, 1e-11);
    close(&y["max"], 1.745_240_643_728_351, 1e-11);
    let [low] = y["violations"].as_array().unwrap().as_slice() else { panic!("{y:#}") };
    let cause = &low["causes"][0];
    assert_eq!((&cause["variable"], &cause["at"], &cause["size"]), (&json!("Turn"), &json!("lower"), &json!(-1.0)));
}

/// 100 mm along x turned by 1° about y (#36601) ends at z = -100 sin 1°. Moved first and turned at
/// the measured point, it stays at 0.
#[test]
fn a_turn_in_space_acts_about_its_pivot() {
    let variables = json!([{"name": "Tilt", "nominal": 1, "tolerance": 0, "unit": "deg"}]);
    let (tilt, arm) = (json!({"turn": {"about": "y", "by": {"variable": "Tilt"}}}), json!({"move": {"x": 100}}));
    for (steps, z) in [(json!([tilt, arm]), -1.745_240_643_728_351), (json!([arm, tilt]), 0.0)] {
        let r = run(&chain(variables.clone(), json!(null), &steps, &[("z", json!({"along": [0, 0, 1]}), json!(null))]));
        close(&r["closing_dimensions"][0]["nominal"], z, 1e-11);
    }
}

/// 30 ±0.3 out and 29.6 ±0.4 back is the sum's example, and `coefficient` turns the insert round.
#[test]
fn a_straight_chain_replies_as_the_sum_does() {
    let mut p = gap(0.3, 0.4, json!({"min": 0, "max": 1}));
    let sum = run(&p);
    p["closing_dimensions"][0]["equation"] = json!({
        "kind": "chain",
        "steps": [{"move": {"x": {"variable": "Housing"}}}, {"move": {"x": {"variable": "Insert", "coefficient": -1}}}],
        "read": {"along": [1, 0, 0]}
    });
    let path = run(&p);
    let (sum, path) = (&sum["closing_dimensions"][0], &path["closing_dimensions"][0]);
    for value in ["nominal", "min", "max"] {
        near(&path[value], sum[value].as_f64().unwrap());
    }
    assert_eq!((path["violations"].as_array().unwrap().len(), &path["undecided"]), (2, &json!([])));
    assert!(sum.get("found").is_none() && sum.get("linear_estimate").is_none(), "{sum:#}");
}

/// 24 arms of 10 mm, each turned by 0° ±60° against the one before. Bent back at once, x is lowest at
/// 10 (cos 60° + cos 120° - 22) = -220. That it keeps above -239.9 would take more work to prove than a
/// request may cost, so the limit stays open.
#[test]
fn a_limit_the_search_cannot_settle_is_undecided() {
    let (mut variables, mut steps) = (Vec::new(), Vec::new());
    for i in 0..24 {
        variables.push(json!({"name": format!("Turn {i}"), "nominal": 0, "tolerance": 60, "unit": "deg"}));
        steps.push(json!({"turn": {"about": "z", "by": {"variable": format!("Turn {i}")}}}));
        steps.push(json!({"move": {"x": 10}}));
    }
    let r = run(&chain(json!(variables), json!("xy"), &json!(steps), &[("x", json!({"along": [1, 0, 0]}), json!({"min": -239.9}))]));
    let d = &r["closing_dimensions"][0];
    assert_eq!((&r["satisfied"], &d["satisfied"], &d["violations"]), (&json!(false), &json!(false), &json!([])), "{d:#}");
    let open = &d["undecided"][0];
    assert_eq!((&open["limit"], &open["guaranteed"], &open["found"]), (&json!("min"), &d["min"], &d["found"]["min"]));
    assert!(open["found"].as_f64().unwrap() >= -220.0 - 1e-9 && open["guaranteed"].as_f64().unwrap() < -239.9, "{open}");
}

#[test]
fn a_refused_chain_names_the_step() {
    let variables = json!([{"name": "Arm", "nominal": 3}, {"name": "Bend", "nominal": 90, "unit": "deg"}]);
    let ask = |steps: &Value| refusal(&chain(variables.clone(), json!("xy"), steps, &[("End", json!("distance"), json!(null))]));
    let turn = |about: &str, by: Value| json!({"turn": {"about": about, "by": by}});
    for (step, why) in [
        (turn("z", json!({"variable": "Bent"})), "the study has no variable `Bent`"),
        (turn("z", json!({"variable": "Arm"})), "a turn takes an angle, but the variable is a length"),
        (turn("x", json!(90)), "a turn about x leaves the plane xy"),
        (json!({"move": {"x": {"variable": "Bend"}}}), "a move takes a length, but the variable is an angle"),
        (json!({"move": {"x": 1, "z": 1}}), "a move along z leaves the plane xy"),
        (json!({"move": {}}), "a move needs `x`, `y` or `z`"),
    ] {
        let said = ask(&json!([{"move": {"x": {"variable": "Arm"}}}, step]));
        assert_eq!(said, format!("closing_dimensions[0] (`End`): steps[1]: {why}"));
    }
    let said = ask(&json!(vec![json!({"move": {"x": 1}}); 257]));
    assert!(said.starts_with("closing_dimensions[0] (`End`): `steps` accepts at most 256 steps"), "{said}");
}
