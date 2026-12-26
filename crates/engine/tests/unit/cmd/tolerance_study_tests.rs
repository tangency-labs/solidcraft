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
    assert!(e.ends_with("measure `Assembly gap`: row 1: the variable is an angle, but a sum takes lengths"), "{e}");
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

/// A study of `variables` whose measures `(id, read, requirement)` are read at the end of one chain.
fn chain(variables: Value, plane: Value, steps: &Value, measures: &[(&str, Value, Value)]) -> Value {
    let measures: Vec<Value> = measures
        .iter()
        .map(|(id, read, requirement)| json!({"id": id, "equation": {"chain": {"plane": plane, "steps": steps, "read": read}}, "requirement": requirement}))
        .collect();
    json!({"definition": {"variables": variables, "measures": measures}})
}

fn close(v: &Value, want: f64, within: f64) {
    assert!((v.as_f64().unwrap_or(f64::NAN) - want).abs() < within, "{v} is not {want}");
}

/// The example of #36601: 3 ±0.1 and 4 ±0.1 mm joined at 90 ±1°. The end is (3, 4), 5 mm away, and
/// moves by 0.6 and 0.8 mm per mm and -2.4 mm per radian. The free ends are 4.819256 mm (short arms,
/// 91°) to 5.183015 mm (long arms, 89°) apart; the straight-line estimate is 5 ±0.181888.
#[test]
fn two_arms_at_a_right_angle_reply_as_the_concept_shows() {
    let variables = json!([
        size("arm_1", "3 mm", deviations("-0.1 mm", "0.1 mm")),
        size("knee", "90 deg", deviations("-1 deg", "1 deg")),
        size("arm_2", "4 mm", deviations("-0.1 mm", "0.1 mm"))
    ]);
    let steps =
        json!([{"move": {"x": {"variable": "arm_1"}}}, {"turn": {"about": "z", "by": {"variable": "knee"}}}, {"move": {"x": {"variable": "arm_2"}}}]);
    let read = [
        ("x", json!({"along": [1, 0, 0]}), json!(null)),
        ("y", json!({"along": [0, 1, 0]}), json!(null)),
        ("met", json!("distance"), json!({"upper": "5.2 mm"})),
        ("narrowly", json!("distance"), json!({"upper": "5.1833 mm"})),
        ("violated", json!("distance"), json!({"upper": "5.18 mm"})),
    ];
    let r = run(&chain(variables, json!("xy"), &steps, &read));
    let [x, y, met, narrowly, violated] = r["measures"].as_array().unwrap().as_slice() else { panic!("{r:#}") };
    near(&x["nominal"], 3.0);
    near(&y["nominal"], 4.0);
    near(&met["nominal"], 5.0);
    for (c, (unit, factor)) in met["contributions"].as_array().unwrap().iter().zip([("mm", 0.6), ("deg", -2.4), ("mm", 0.8)]) {
        assert_eq!(c["unit"], unit);
        near(&c["factor"], factor);
    }
    for range in [&met["worst_case"], &met["found"]] {
        close(&range["lower"], 4.819_256, 1e-6);
        close(&range["upper"], 5.183_015, 1e-6);
    }
    close(&met["linear_estimate"]["lower"], 4.818_112, 1e-6);
    close(&met["linear_estimate"]["upper"], 5.181_888, 1e-6);
    // 5 - 0.6 * 3 - 0.8 * 4 + 2.4 * pi / 2
    close(&met["linear_estimate"]["constant"], 1.2 * std::f64::consts::PI, 1e-11);
    assert_eq!((&met["status"], &narrowly["status"], &violated["status"]), (&json!("met"), &json!("met"), &json!("violated")));
    close(&violated["margins"]["upper"], -0.003_015, 1e-6);
    let causes = violated["violations"][0]["causes"].as_array().unwrap();
    let knee = causes.iter().find(|c| c["variable"] == "knee").unwrap();
    assert_eq!((causes.len(), &knee["at"]), (3, &json!("lower")));
    near(&knee["size"], 89.0);
}

/// 100 mm turning by ±1° (#36600): x = 100 cos a is highest at 0°, between the limits, and
/// y = 100 sin a runs to ±1.7452406437 mm at them.
#[test]
fn a_turning_link_reports_the_extreme_between_its_limits() {
    let variables = json!([size("turn", "0 deg", deviations("-1 deg", "1 deg"))]);
    let steps = json!([{"turn": {"about": "z", "by": {"variable": "turn"}}}, {"move": {"x": "100 mm"}}]);
    let read = [
        ("x", json!({"along": [1, 0, 0]}), json!({"upper": "99.99 mm"})),
        ("y", json!({"along": [0, 1, 0]}), json!({"lower": "-1.745 mm", "upper": "1.746 mm"})),
    ];
    let r = run(&chain(variables, json!("xy"), &steps, &read));
    let (x, y) = (&r["measures"][0], &r["measures"][1]);
    close(&x["worst_case"]["upper"], 100.0, 1e-11);
    close(&x["worst_case"]["lower"], 99.984_769_515_639_12, 1e-11);
    assert_eq!((&x["contributions"][0]["size_at_upper"], &x["status"], &r["satisfied"]), (&json!(0.0), &json!("violated"), &json!(false)));
    close(&x["violations"][0]["by"], 0.01, 1e-11);
    close(&y["worst_case"]["lower"], -1.745_240_643_728_351, 1e-11);
    close(&y["worst_case"]["upper"], 1.745_240_643_728_351, 1e-11);
    let [low] = y["violations"].as_array().unwrap().as_slice() else { panic!("{y:#}") };
    let cause = &low["causes"][0];
    assert_eq!((&cause["variable"], &cause["at"]), (&json!("turn"), &json!("lower")));
    near(&cause["size"], -1.0);
}

/// 100 mm along x turned by 1° about y (#36601) ends at z = -100 sin 1°. Moved first and turned at
/// the measured point, it stays at 0.
#[test]
fn a_turn_in_space_acts_about_its_pivot() {
    let variables = json!([size("tilt", "1 deg", json!("exact"))]);
    let (tilt, arm) = (json!({"turn": {"about": "y", "by": {"variable": "tilt"}}}), json!({"move": {"x": "100 mm"}}));
    for (steps, z) in [(json!([tilt, arm]), -1.745_240_643_728_351), (json!([arm, tilt]), 0.0)] {
        let r = run(&chain(variables.clone(), json!(null), &steps, &[("z", json!({"along": [0, 0, 1]}), json!(null))]));
        close(&r["measures"][0]["nominal"], z, 1e-11);
    }
}

/// 30 ±0.3 out and 29.6 ±0.4 back, with a turn of 0° between them, is the sum's example.
#[test]
fn a_straight_chain_replies_as_the_sum_does() {
    let mut p = gap("0.3 mm", "0.4 mm", json!({"lower": "0 mm", "upper": "1 mm"}));
    let sum = run(&p);
    p["definition"]["measures"][0]["equation"] = json!({"chain": {
        "steps": [
            {"move": {"x": {"variable": "housing"}}},
            {"turn": {"about": "z", "by": "0 deg"}},
            {"move": {"x": {"variable": "insert", "factor": -1}}}
        ],
        "read": {"along": [1, 0, 0]}
    }});
    let path = run(&p);
    let (sum, path) = (&sum["measures"][0], &path["measures"][0]);
    near(&path["nominal"], 0.4);
    for (range, side, want) in [("worst_case", "lower", -0.3), ("worst_case", "upper", 1.1), ("margins", "lower", -0.3), ("margins", "upper", -0.1)] {
        near(&sum[range][side], want);
        near(&path[range][side], want);
    }
    assert_eq!(path["violations"].as_array().unwrap().len(), 2);
    assert!(sum.get("found").is_none() && sum.get("linear_estimate").is_none(), "{sum:#}");
}

/// 24 arms of 10 mm, each turned by 0° ±60° against the one before. Bent back at once, x is lowest at
/// 10 (cos 60° + cos 120° - 22) = -220. That it keeps above -239.9 would take more work to prove than a
/// request may cost, so the limit stays open.
#[test]
fn a_limit_the_search_cannot_settle_is_undecided() {
    let (mut variables, mut steps) = (Vec::new(), Vec::new());
    for i in 0..24 {
        variables.push(size(&format!("t{i}"), "0 deg", deviations("-60 deg", "60 deg")));
        steps.push(json!({"turn": {"about": "z", "by": {"variable": format!("t{i}")}}}));
        steps.push(json!({"move": {"x": "10 mm"}}));
    }
    let r = run(&chain(json!(variables), json!("xy"), &json!(steps), &[("x", json!({"along": [1, 0, 0]}), json!({"lower": "-239.9 mm"}))]));
    let m = &r["measures"][0];
    assert_eq!((&r["satisfied"], &m["status"], &m["undecided"]), (&json!(false), &json!("undecided"), &json!(["lower"])), "{m:#}");
    assert_eq!(m["violations"], json!([]));
    assert!(m["found"]["lower"].as_f64().unwrap() >= -220.0 - 1e-9 && m["worst_case"]["lower"].as_f64().unwrap() < -239.9, "{m:#}");
}

/// 24 fixed arms of 10 mm at 15° close to a ring, at an upper limit of 0. 100 arms at 45° add up more
/// rounding than a millionth of a mm and are refused. A direction may have any length.
#[test]
fn a_ring_closes_and_a_chain_too_long_to_know_is_refused() {
    let curl = |n: usize, angle: &str, read: Value| {
        let steps: Vec<Value> = (0..n).flat_map(|_| [json!({"turn": {"about": "z", "by": angle}}), json!({"move": {"x": "10 mm"}})]).collect();
        chain(json!([size("unused", "1 mm", json!("exact"))]), json!("xy"), &json!(steps), &[("end", read, json!({"upper": "0 mm"}))])
    };
    let r = run(&curl(24, "15 deg", json!("distance")));
    let m = &r["measures"][0];
    assert_eq!((&m["status"], &r["satisfied"]), (&json!("at_limit"), &json!(true)), "{m:#}");
    assert!(m["found"]["lower"].as_f64().unwrap() >= 0.0 && m["found"]["lower"].as_f64() <= m["found"]["upper"].as_f64(), "{m:#}");
    let said = refusal(&curl(100, "45 deg", json!("distance")));
    assert!(said.starts_with("measure `end`: the chain is too long or its numbers are too large"), "{said}");
    for length in [1e-10, 1e200] {
        // One arm at 90°, read against y.
        near(&run(&curl(1, "90 deg", json!({"along": [0, -length, 0]})))["measures"][0]["nominal"], -10.0);
    }
}

#[test]
fn a_refused_chain_names_the_step() {
    let variables = json!([size("arm", "3 mm", json!("exact")), size("bend", "90 deg", json!("exact"))]);
    let ask = |steps: &Value| refusal(&chain(variables.clone(), json!("xy"), steps, &[("end", json!("distance"), json!(null))]));
    let turn = |about: &str, by: Value| json!({"turn": {"about": about, "by": by}});
    for (step, why) in [
        (turn("z", json!({"variable": "bent"})), "measure `end`, step 2: variable `bent` is not defined in this study"),
        (turn("z", json!({"variable": "arm"})), "measure `end`: step 2: a turn takes an angle, but the variable is a length"),
        (turn("x", json!("90 deg")), "measure `end`: step 2: a turn about x leaves the plane xy"),
        (json!({"move": {"x": {"variable": "bend"}}}), "measure `end`: step 2: a move takes a length, but the variable is an angle"),
        (json!({"move": {"x": "1 mm", "z": "1 mm"}}), "measure `end`: step 2: a move along z leaves the plane xy"),
        (json!({"move": {}}), "measure `end`: step 2: a move needs `x`, `y` or `z`"),
    ] {
        assert_eq!(ask(&json!([{"move": {"x": {"variable": "arm"}}}, step])), why);
    }
    let said = ask(&json!([turn("z", json!("5 mm"))]));
    assert!(said.contains("measure `end`, step 1: `by`") && said.contains("expected an angle"), "{said}");
    let said = ask(&json!(vec![json!({"move": {"x": "1 mm"}}); 257]));
    assert!(said.starts_with("measure `end`: `steps` accepts at most 256 steps"), "{said}");

    let said = ask(&json!(vec![json!({"move": {"x": "1e308 mm"}}); 3]));
    assert_eq!(said, "measure `end`: the values overflowed finite double precision");

    let mut p = chain(variables.clone(), json!(null), &json!([{"move": {"x": "1 mm"}}]), &[("end", json!("distance"), json!(null))]);
    p["definition"]["measures"][0]["equation"]["constant"] = json!("1 mm");
    assert!(refusal(&p).starts_with("measure `end`: `constant` belongs to `linear`"));
    p["definition"]["measures"][0]["equation"] = json!({});
    assert_eq!(refusal(&p), "measure `end`: `equation` needs either `linear` or `chain`");
    // An angle's limits are angles.
    p["definition"]["variables"][1]["limits"] = deviations("-1 mm", "1 mm");
    assert!(refusal(&p).contains("row 2 `bend`: `limits.deviations.lower`"));
}
