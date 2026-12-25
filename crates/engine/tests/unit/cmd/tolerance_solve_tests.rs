//! `tolerance.study.solve` (#36610): the reply against hand-derived values, and what it refuses.

use serde_json::Value;
use solidcraft_derive::json;

fn run(p: &Value) -> Value {
    crate::session().execute("tolerance.study.solve", p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refusal(p: &Value) -> String {
    let e = crate::session().execute("tolerance.study.solve", p).unwrap_err().to_string();
    e.strip_prefix("invalid parameters for `tolerance.study.solve`: ").unwrap_or_else(|| panic!("{e}")).to_string()
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-12, "{v} is not {want}");
}

/// `variables` in the order space, part: the space less the part, in `min` to `max`.
fn chain(space: Value, part: Value, min: f64, max: f64, find: &str) -> Value {
    let (of_space, of_part) = (json!({"variable": space["name"]}), json!({"variable": part["name"], "coefficient": -1}));
    let variable = part["name"].clone();
    json!({
        "variables": [space, part],
        "closing_dimensions": [{
            "name": "Remaining space",
            "equation": {"kind": "linear", "terms": [of_space, of_part]},
            "requirement": {"min": min, "max": max}
        }],
        "solve": {"find": find, "variable": variable}
    })
}

fn shim(tolerance: f64, adjust: &Value, find: &str) -> Value {
    let part = json!({"name": "Shim", "nominal": 0.25, "tolerance": tolerance, "adjust": adjust});
    chain(json!({"name": "Gap", "nominal": 0.5, "tolerance": 0.1}), part, 0.15, 0.35, find)
}

/// #36606: a gap of 0.40 to 0.60 must keep 0.15 to 0.35. 0.25 leaves exactly that, 0.20 leaves 0.20
/// to 0.40 and 0.30 leaves 0.10 to 0.30. With ±0.01 on the shim 0.22 vary and 0.20 are allowed.
#[test]
fn only_an_exact_shim_of_a_quarter_millimetre_works() {
    for adjust in [json!({"choices": [0.2, 0.25, 0.3]}), json!({"from": 0.2, "to": 0.3, "step": 0.05})] {
        let r = run(&shim(0.0, &adjust, "setting"));
        assert_eq!((&r["possible"], &r["variable"], &r["closing_dimension"]), (&json!(true), &json!("Shim"), &json!("Remaining space")));
        assert!(r.get("short_by").is_none(), "{r:#}");
        let a = &r["answer"];
        near(&a["best"], 0.25);
        near(&a["sizes"]["min"], 0.25);
        near(&a["sizes"]["max"], 0.25);
        let choices = a["choices"].as_array().unwrap();
        assert_eq!(choices.len(), 3);
        for (c, (size, works, min, max)) in choices.iter().zip([(0.2, false, 0.2, 0.4), (0.25, true, 0.15, 0.35), (0.3, false, 0.1, 0.3)]) {
            assert_eq!(c["works"], works, "{a:#}");
            near(&c["size"], size);
            near(&c["min"], min);
            near(&c["max"], max);
        }
        near(&choices[0]["misses_by"], 0.05);
        assert_eq!(r["decided_by"].as_array().unwrap().len(), 1);
        near(&r["decided_by"][0]["width"], 0.2);

        let r = run(&shim(0.01, &adjust, "setting"));
        assert_eq!(r["possible"], false);
        near(&r["short_by"], 0.02);
        near(&r["answer"]["closest"], 0.25);
        assert!(r["answer"].get("best").is_none() && r["answer"].get("sizes").is_none(), "{r:#}");
        assert!(r["answer"]["choices"].as_array().unwrap().iter().all(|c| c["works"] == false), "{r:#}");
        assert_eq!((&r["decided_by"][0]["variable"], &r["decided_by"][1]["variable"]), (&json!("Gap"), &json!("Shim")));
    }
    // Picked after measuring: 0.40 - 0.16 to 0.60 - 0.34.
    let r = run(&shim(0.01, &json!(null), "travel"));
    near(&r["answer"]["from"], 0.24);
    near(&r["answer"]["to"], 0.26);
    let r = run(&shim(0.0, &json!(null), "travel"));
    assert!(r["possible"] == true && r["answer"].get("from").is_none(), "{r:#}");
    near(&r["answer"]["one_setting"]["min"], 0.25);
}

/// #36606: 0.50 ±0.40 in 0.20 to 0.80 is 0.20 wider than allowed, 0.10 past each limit at the best
/// nominal size. A shift helps one side and costs the other as much.
#[test]
fn a_gap_that_is_too_wide_says_by_how_much() {
    let mut p = chain(json!({"name": "Gap", "nominal": 0.5, "tolerance": 0.4}), json!({"name": "Part", "nominal": 0}), 0.2, 0.8, "setting");
    p["solve"]["variable"] = json!("Gap");
    p["variables"][0]["adjust"] = json!({"choices": [0.5]});
    let r = run(&p);
    assert_eq!(r["possible"], false);
    near(&r["short_by"], 0.2);
    near(&r["answer"]["closest"], 0.5);
    near(&r["answer"]["choices"][0]["misses_by"], 0.1);
}

/// #36610: 9 to 11 less a spring must leave 1: from 8 to 10. A spring of 8.5 to 10 is 0.5 short. To
/// leave 0.9 to 1.1 it takes from 8.1 to 9.9. One setting does neither.
#[test]
fn a_spring_that_is_too_short_says_what_is_missing() {
    let spring = |adjust: Value, tolerance: f64, room: f64, find: &str| {
        let part = json!({"name": "Spring", "nominal": 9, "tolerance": tolerance, "adjust": adjust});
        run(&chain(json!({"name": "Space", "nominal": 10, "tolerance": 1}), part, 1.0 - room, 1.0 + room, find))
    };
    let r = spring(json!({"from": 8.5, "to": 10}), 0.0, 0.0, "travel");
    let answer = json!({"find": "travel", "from": 8.0, "to": 10.0, "missing_low": 0.5, "missing_high": 0.0, "missing_between": 0.0, "choices": []});
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &answer));
    let r = spring(json!({"from": 8, "to": 10}), 0.0, 0.1, "travel");
    assert_eq!(r["possible"], true);
    near(&r["answer"]["from"], 8.1);
    near(&r["answer"]["to"], 9.9);
    let r = spring(json!({"from": 8, "to": 10, "step": 0.5}), 0.0, 0.1, "travel");
    assert_eq!((&r["possible"], r["answer"]["choices"].as_array().unwrap().len()), (&json!(false), 5));
    near(&r["answer"]["missing_between"], 0.15);
    let r = spring(json!(null), 0.0, 0.1, "setting");
    assert_eq!(r["possible"], false);
    near(&r["short_by"], 1.8);
    // Set only to ±0.15, 0.3 against 0.2 allowed.
    let r = spring(json!(null), 0.15, 0.1, "travel");
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &json!({"find": "travel", "choices": []})));
    near(&r["short_by"], 0.1);
}

/// A setting that exists but that the travel does not reach: 0.4 to 0.6 less x in 0 to 0.5 takes x
/// from 0.1 to 0.4.
#[test]
fn a_setting_out_of_reach_is_not_moved_to_the_nearest_one() {
    let with = |adjust: Value| {
        let part = json!({"name": "Part", "nominal": 0, "adjust": adjust});
        run(&chain(json!({"name": "Gap", "nominal": 0.5, "tolerance": 0.1}), part, 0.0, 0.5, "setting"))
    };
    let r = with(json!({"from": 0.75, "to": 1}));
    assert!(r["possible"] == false && r["answer"].get("best").is_none() && r.get("short_by").is_none(), "{r:#}");
    near(&r["answer"]["missing_low"], 0.35);
    let r = with(json!({"from": 0.3, "to": 1}));
    assert_eq!(r["possible"], true);
    near(&r["answer"]["best"], 0.35);
}

/// The concept's example: 0 to 1 allowed, the insert uses 0.8, so 30.1 ±0.1 is left for the housing.
#[test]
fn a_tolerance_is_what_the_others_leave() {
    let of = |insert: f64| {
        let part = json!({"name": "Insert", "nominal": 29.6, "tolerance": insert, "adjust": {"choices": [29.5]}});
        let mut p = chain(json!({"name": "Housing", "nominal": 30, "tolerance": 0.3}), part, 0.0, 1.0, "tolerance");
        p["solve"]["variable"] = json!("Housing");
        p
    };
    let r = run(&of(0.4));
    near(&r["answer"]["width"], 0.2);
    near(&r["answer"]["nominal"], 30.1);
    near(&r["answer"]["tolerance"], 0.1);
    assert_eq!(r["kept_at_nominal"], json!(["Insert"]));
    assert_eq!(r["decided_by"].as_array().unwrap().len(), 1);
    let r = run(&of(0.6));
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &json!({"find": "tolerance"})));
    near(&r["short_by"], 0.2);
    let mut open = of(0.4);
    open["closing_dimensions"][0]["requirement"] = json!({"min": 0});
    let r = run(&open);
    near(&r["answer"]["sizes"]["min"], 30.0);
    assert!(r["possible"] == true && r["answer"]["sizes"].get("max").is_none() && r["answer"].get("width").is_none(), "{r:#}");
}

/// `adjust` is for solving: an evaluation keeps to the nominal size.
#[test]
fn an_evaluation_takes_no_notice_of_adjust() {
    let evaluate = |adjust: &Value| {
        let mut p = shim(0.01, adjust, "setting");
        p.as_object_mut().unwrap().remove("solve");
        crate::session().execute("tolerance.study.evaluate", &p).unwrap()
    };
    assert_eq!(evaluate(&json!({"choices": [0.2]})), evaluate(&json!(null)));
}

#[test]
fn a_refused_question_names_the_row_and_the_reason() {
    let base = shim(0.0, &json!(null), "setting");
    let with = |pointer: &str, value: Value| {
        let mut p = base.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let adjust = |value: Value| with("/variables/1/adjust", value);
    let shape = "variables[1] (`Shim`): `adjust`: give `choices`, or `from` and `to` with or without `step`";
    for (p, why) in [
        (with("/solve/variable", json!("Shm")), "`solve.variable`: `variables` has no `Shm`"),
        (
            with("/solve", json!({"find": "travel", "variable": "Shim", "closing_dimension": "Gap"})),
            "`solve.closing_dimension`: `closing_dimensions` has no `Gap`",
        ),
        (adjust(json!({"choices": []})), "variables[1] (`Shim`): `adjust`: `choices` must contain at least 1 size"),
        (adjust(json!({"choices": vec![0.5; 1001]})), "variables[1] (`Shim`): `adjust`: at most 1000 sizes can be tried"),
        (adjust(json!({"from": 0, "to": 1, "step": 1e-300})), "variables[1] (`Shim`): `adjust`: at most 1000 sizes can be tried"),
        (adjust(json!({"from": 1, "to": 0})), "variables[1] (`Shim`): `adjust`: `from` must be <= `to`"),
        (adjust(json!({"choices": [1], "from": 0, "to": 1})), shape),
        (adjust(json!({"from": 1})), shape),
        (adjust(json!({})), shape),
        (
            with("/closing_dimensions/0/requirement", json!(null)),
            "closing_dimensions[0] (`Remaining space`): `requirement` is needed to solve for a variable",
        ),
        (
            with("/closing_dimensions/0/equation/terms", json!([{"variable": "Gap"}])),
            "closing_dimensions[0] (`Remaining space`): variables[1] (`Shim`) has the factor 0, so no setting can change the result",
        ),
        (with("/variables/0/tolerance", json!(-0.1)), "variables[0] (`Gap`): `tolerance` must be finite and >= 0"),
    ] {
        assert_eq!(refusal(&p), why, "{p}");
    }
    let mut two = base.clone();
    let mut second = two["closing_dimensions"][0].clone();
    second["name"] = json!("Other");
    two["closing_dimensions"].as_array_mut().unwrap().push(second);
    assert_eq!(refusal(&two), "`solve.closing_dimension`: name one of `closing_dimensions`, there are 2");
    two["solve"]["closing_dimension"] = json!("Other");
    assert_eq!(run(&two)["closing_dimension"], "Other");
    // A misspelt entry is refused in every check mode: ignored, any size would pass for available.
    let e = refusal(&adjust(json!({"choice": [0.2]})));
    assert!(e.contains("choice"), "{e}");
}
