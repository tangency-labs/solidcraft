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

/// A gap of 0.50 ±`gap` less a part of 0 ±`part`.
fn chain(gap: f64, part: f64, requirement: Value, solve: Value) -> Value {
    json!({
        "variables": [{"name": "Gap", "nominal": 0.5, "tolerance": gap}, {"name": "Part", "nominal": 0, "tolerance": part}],
        "closing_dimensions": [{
            "name": "Play",
            "equation": {"kind": "linear", "terms": [{"variable": "Gap"}, {"variable": "Part", "coefficient": -1}]},
            "requirement": requirement
        }],
        "solve": solve
    })
}

/// The shims of #36606: a gap of 0.40 to 0.60 must keep 0.15 to 0.35. 0.25 leaves exactly that, 0.20
/// leaves 0.20 to 0.40 and 0.30 leaves 0.10 to 0.30. ±0.01 on the shim takes the last room.
#[test]
fn only_an_exact_shim_of_a_quarter_millimetre_works() {
    let window = json!({"min": 0.15, "max": 0.35});
    for available in [json!({"kind": "list", "values": [0.2, 0.25, 0.3]}), json!({"kind": "steps", "from": 0.2, "to": 0.3, "step": 0.05})] {
        let solve = json!({"find": "setting", "variable": "Part", "available": available});
        let r = run(&chain(0.1, 0.0, window.clone(), solve.clone()));
        assert_eq!((&r["possible"], &r["variable"], &r["closing_dimension"]), (&json!(true), &json!("Part"), &json!("Play")));
        assert!(r.get("misses_by").is_none(), "{r:#}");
        let a = &r["answer"];
        near(&a["best"], 0.25);
        let choices = a["choices"].as_array().unwrap();
        assert_eq!(choices.len(), 3);
        for (c, (value, works, min, max)) in choices.iter().zip([(0.2, false, 0.2, 0.4), (0.25, true, 0.15, 0.35), (0.3, false, 0.1, 0.3)]) {
            assert_eq!(c["works"], works, "{a:#}");
            near(&c["value"], value);
            near(&c["min"], min);
            near(&c["max"], max);
        }
        near(&choices[0]["misses_by"], 0.05);

        let r = run(&chain(0.1, 0.01, window.clone(), solve));
        assert_eq!(r["possible"], false);
        near(&r["misses_by"], 0.01);
        near(&r["answer"]["best"], 0.25);
        assert!(r["answer"]["choices"].as_array().unwrap().iter().all(|c| c["works"] == false), "{r:#}");
    }
}

/// #36606: 0.50 ±0.40 in 0.20 to 0.80 passes by 0.10 at 0.10 and at 0.90; a shift helps one side
/// and costs the other as much.
#[test]
fn a_gap_that_is_too_wide_says_by_how_much_at_the_best_nominal() {
    let window = json!({"min": 0.2, "max": 0.8});
    let r = run(&chain(0.4, 0.0, window.clone(), json!({"find": "setting", "variable": "Gap"})));
    assert_eq!(r["possible"], false);
    near(&r["misses_by"], 0.1);
    near(&r["answer"]["best"], 0.5);
    assert!(r["answer"].get("min").is_none() && r["answer"].get("max").is_none());
    // The other part has no room either, and no nominal value gives it some.
    let r = run(&chain(0.4, 0.0, window, json!({"find": "tolerance", "variable": "Part"})));
    assert_eq!(r["answer"], json!({"find": "tolerance", "fits_when_moved": false}));
    near(&r["misses_by"], 0.1);
}

/// The gap is 0.10 to 0.90 and must become 0.45 to 0.55: from 0.90 - 0.55 = 0.35 back to
/// 0.10 - 0.45 = -0.35. A gap of ±0.05 needs no adjusting.
#[test]
fn travel_is_the_way_between_the_extreme_assemblies() {
    let window = json!({"min": 0.45, "max": 0.55});
    let solve = json!({"find": "travel", "variable": "Part"});
    let r = run(&chain(0.4, 0.0, window.clone(), solve.clone()));
    assert_eq!((&r["possible"], &r["answer"]["needed"]), (&json!(true), &json!(true)));
    near(&r["answer"]["from"], -0.35);
    near(&r["answer"]["to"], 0.35);
    near(&r["answer"]["length"], 0.7);
    let r = run(&chain(0.05, 0.0, window.clone(), solve.clone()));
    assert_eq!(r["answer"], json!({"find": "travel", "needed": false, "length": 0.0}));
    // Set only to ±0.07 it passes 0.10 of room by 0.02 on either side.
    let r = run(&chain(0.4, 0.07, window, solve));
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &json!({"find": "travel", "needed": true})));
    near(&r["misses_by"], 0.02);
}

/// 0.40 to 0.60 less the part in 0.15 to 0.90: the part may grow by 0.25 and shrink by 0.30.
#[test]
fn a_tolerance_is_what_the_others_leave() {
    let solve = json!({"find": "tolerance", "variable": "Part"});
    // The part's own ±5 in the request plays no part.
    let r = run(&chain(0.1, 5.0, json!({"min": 0.15, "max": 0.9}), solve.clone()));
    assert_eq!(r["possible"], true);
    near(&r["answer"]["plus"], 0.25);
    near(&r["answer"]["minus"], -0.3);
    near(&r["answer"]["symmetric"], 0.25);
    let r = run(&chain(0.1, 0.0, json!({"min": 0.15}), solve.clone()));
    assert!(r["answer"].get("minus").is_none(), "nothing limits a smaller part: {r:#}");
    near(&r["answer"]["symmetric"], 0.25);
    // 0.40 to 0.60 against 0.70 to 1.00: 0.30 short, and 0.3 of room for 0.2 if it were moved.
    let r = run(&chain(0.1, 0.0, json!({"min": 0.7, "max": 1.0}), solve));
    assert_eq!(r["answer"], json!({"find": "tolerance", "fits_when_moved": true}));
    near(&r["misses_by"], 0.3);
}

#[test]
fn a_refused_question_names_the_row_and_the_reason() {
    let window = json!({"min": 0.0, "max": 1.0});
    let ask = |solve: Value| chain(0.1, 0.0, window.clone(), solve);
    let travel = json!({"find": "travel", "variable": "Part"});
    for (p, why) in [
        (ask(json!({"find": "travel", "variable": "Prt"})), "`solve.variable`: `variables` has no `Prt`"),
        (
            ask(json!({"find": "travel", "variable": "Part", "closing_dimension": "Gap"})),
            "`solve.closing_dimension`: `closing_dimensions` has no `Gap`",
        ),
        (
            ask(json!({"find": "setting", "variable": "Part", "available": {"kind": "list", "values": []}})),
            "`solve.available`: `values` must contain at least 1 value",
        ),
        (
            ask(json!({"find": "setting", "variable": "Part", "available": {"kind": "list", "values": vec![0.5; 1001]}})),
            "`solve.available`: at most 1000 values can be tried",
        ),
        (
            ask(json!({"find": "setting", "variable": "Part", "available": {"kind": "steps", "from": 0, "to": 1, "step": 1e-300}})),
            "`solve.available`: at most 1000 values can be tried",
        ),
        (chain(0.1, 0.0, json!(null), travel.clone()), "closing_dimensions[0] (`Play`): `requirement` is needed to solve for a variable"),
        (chain(-0.1, 0.0, window.clone(), travel.clone()), "variables[0] (`Gap`): `tolerance` must be finite and >= 0"),
    ] {
        assert_eq!(refusal(&p), why, "{p}");
    }
    let mut two = ask(travel);
    let mut second = two["closing_dimensions"][0].clone();
    second["name"] = json!("Other");
    two["closing_dimensions"].as_array_mut().unwrap().push(second);
    assert_eq!(refusal(&two), "`solve.closing_dimension`: name one of `closing_dimensions`, there are 2");
    two["solve"]["closing_dimension"] = json!("Other");
    assert_eq!(run(&two)["closing_dimension"], "Other");
    // Ignored, a choice given with the wrong question would pass for one that was tried.
    let e = refusal(&ask(json!({"find": "travel", "variable": "Part", "available": {"kind": "list", "values": [1]}})));
    assert!(e.contains("available"), "{e}");
}
