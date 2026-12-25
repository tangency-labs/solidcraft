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

/// A size of `nominal` ±`tolerance` mm.
fn size(id: &str, nominal: f64, tolerance: f64, adjust: &Value) -> Value {
    let limits = if tolerance == 0.0 {
        json!("exact")
    } else {
        json!({"deviations": {"lower": format!("-{tolerance} mm"), "upper": format!("{tolerance} mm")}})
    };
    json!({"id": id, "nominal": {"expression": format!("{nominal} mm")}, "limits": limits, "adjust": adjust})
}

/// The space less the part, in `lower` to `upper`; the question is about the part.
fn chain(space: Value, part: Value, lower: f64, upper: f64, find: &str) -> Value {
    let linear = json!([{"variable": space["id"], "factor": 1}, {"variable": part["id"], "factor": -1}]);
    let variable = part["id"].clone();
    json!({
        "definition": {
            "variables": [space, part],
            "measures": [{
                "id": "rest",
                "name": "Remaining space",
                "equation": {"linear": linear},
                "requirement": {"lower": format!("{lower} mm"), "upper": format!("{upper} mm")}
            }]
        },
        "find": find,
        "variable": variable
    })
}

fn shim(tolerance: f64, adjust: &Value, find: &str) -> Value {
    let mut p = chain(size("gap", 0.5, 0.1, &json!(null)), size("shim", 0.25, tolerance, adjust), 0.15, 0.35, find);
    p["definition"]["variables"][1]["name"] = json!("Shim");
    p
}

/// #36606: a gap of 0.40 to 0.60 must keep 0.15 to 0.35. 0.25 leaves exactly that, 0.20 leaves 0.20
/// to 0.40 and 0.30 leaves 0.10 to 0.30. With ±0.01 on the shim 0.22 vary and 0.20 are allowed.
#[test]
fn only_an_exact_shim_of_a_quarter_millimetre_works() {
    for adjust in [json!({"choices": ["0.20 mm", "0.25 mm", "0.30 mm"]}), json!({"from": "0.2 mm", "to": "0.3 mm", "step": "0.05 mm"})] {
        let r = run(&shim(0.0, &adjust, "setting"));
        assert_eq!((&r["possible"], &r["variable"], &r["name"], &r["measure"]), (&json!(true), &json!("shim"), &json!("Shim"), &json!("rest")));
        assert!(r.get("short_by").is_none(), "{r:#}");
        let a = &r["answer"];
        near(&a["best"], 0.25);
        near(&a["sizes"]["lower"], 0.25);
        near(&a["sizes"]["upper"], 0.25);
        let choices = a["choices"].as_array().unwrap();
        assert_eq!(choices.len(), 3);
        for (c, (size, works, min, max)) in choices.iter().zip([(0.2, false, 0.2, 0.4), (0.25, true, 0.15, 0.35), (0.3, false, 0.1, 0.3)]) {
            assert_eq!(c["works"], works, "{a:#}");
            near(&c["size"], size);
            near(&c["worst_case"]["lower"], min);
            near(&c["worst_case"]["upper"], max);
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
        assert_eq!((&r["decided_by"][0]["variable"], &r["decided_by"][1]["variable"]), (&json!("gap"), &json!("shim")));
    }
    // Picked after measuring: 0.40 - 0.16 to 0.60 - 0.34.
    let r = run(&shim(0.01, &json!(null), "travel"));
    near(&r["answer"]["from"], 0.24);
    near(&r["answer"]["to"], 0.26);
    let r = run(&shim(0.0, &json!(null), "travel"));
    assert!(r["possible"] == true && r["answer"].get("from").is_none(), "{r:#}");
    near(&r["answer"]["one_setting"]["lower"], 0.25);
}

/// #36606: 0.50 ±0.40 in 0.20 to 0.80 is 0.20 wider than allowed, 0.10 past each limit at the best
/// nominal size. A shift helps one side and costs the other as much.
#[test]
fn a_gap_that_is_too_wide_says_by_how_much() {
    let mut p = chain(size("gap", 0.5, 0.4, &json!({"choices": ["0.5 mm"]})), size("part", 0.0, 0.0, &json!(null)), 0.2, 0.8, "setting");
    p["variable"] = json!("gap");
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
        run(&chain(size("space", 10.0, 1.0, &json!(null)), size("spring", 9.0, tolerance, &adjust), 1.0 - room, 1.0 + room, find))
    };
    let r = spring(json!({"from": "8.5 mm", "to": "10 mm"}), 0.0, 0.0, "travel");
    let answer = json!({"find": "travel", "from": 8.0, "to": 10.0, "missing_low": 0.5, "missing_high": 0.0, "missing_between": 0.0, "choices": []});
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &answer));
    let r = spring(json!({"from": "8 mm", "to": "10 mm"}), 0.0, 0.1, "travel");
    assert_eq!(r["possible"], true);
    near(&r["answer"]["from"], 8.1);
    near(&r["answer"]["to"], 9.9);
    let r = spring(json!({"from": "8 mm", "to": "1 cm", "step": "0.5 mm"}), 0.0, 0.1, "travel");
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
    let with = |adjust: Value| run(&chain(size("gap", 0.5, 0.1, &json!(null)), size("part", 0.0, 0.0, &adjust), 0.0, 0.5, "setting"));
    let r = with(json!({"from": "0.75 mm", "to": "1 mm"}));
    assert!(r["possible"] == false && r["answer"].get("best").is_none() && r.get("short_by").is_none(), "{r:#}");
    near(&r["answer"]["missing_low"], 0.35);
    let r = with(json!({"from": "0.3 mm", "to": "1 mm"}));
    assert_eq!(r["possible"], true);
    near(&r["answer"]["best"], 0.35);
}

/// The concept's example: 0 to 1 allowed, the insert uses 0.8, so 30.1 ±0.1 is left for the housing.
#[test]
fn a_tolerance_is_what_the_others_leave() {
    let of = |insert: f64| {
        let part = size("insert", 29.6, insert, &json!({"choices": ["29.5 mm"]}));
        let mut p = chain(size("housing", 30.0, 0.3, &json!(null)), part, 0.0, 1.0, "tolerance");
        p["variable"] = json!("housing");
        p
    };
    let r = run(&of(0.4));
    near(&r["answer"]["width"], 0.2);
    near(&r["answer"]["nominal"], 30.1);
    near(&r["answer"]["tolerance"], 0.1);
    assert_eq!(r["kept_at_nominal"], json!(["insert"]));
    assert_eq!(r["decided_by"].as_array().unwrap().len(), 1);
    let r = run(&of(0.6));
    assert_eq!((&r["possible"], &r["answer"]), (&json!(false), &json!({"find": "tolerance"})));
    near(&r["short_by"], 0.2);
    let mut open = of(0.4);
    open["definition"]["measures"][0]["requirement"] = json!({"lower": "0 mm"});
    let r = run(&open);
    near(&r["answer"]["sizes"]["lower"], 30.0);
    assert!(r["possible"] == true && r["answer"]["sizes"].get("upper").is_none() && r["answer"].get("width").is_none(), "{r:#}");
}

/// `adjust` is for solving: an evaluation keeps to the nominal size.
#[test]
fn an_evaluation_takes_no_notice_of_adjust() {
    let evaluate = |adjust: &Value| {
        let mut p = shim(0.01, adjust, "setting");
        p = json!({"definition": p["definition"].take()});
        crate::session().execute("tolerance.study.evaluate", &p).unwrap()
    };
    assert_eq!(evaluate(&json!({"choices": ["0.2 mm"]})), evaluate(&json!(null)));
}

/// Agents may run it beside a pending job, and the window answers it on a copy: it changes nothing.
#[test]
fn solving_only_reads() {
    use solidcraft_engine::control_pending::{Effect, command_effect, command_reads_only};
    assert!(command_reads_only("tolerance.study.solve"));
    assert_eq!(command_effect("tolerance.study.solve", &shim(0.0, &json!(null), "setting")), Effect::ReadsOnly);
}

/// The sizes may come from the design's parameters.
#[test]
fn choices_are_expressions() {
    let mut session = crate::session();
    session.execute("parameters.add", &json!({"name": "stock", "expression": "0.5 mm"})).unwrap();
    let r = session.execute("tolerance.study.solve", &shim(0.0, &json!({"choices": ["stock", "stock / 2"]}), "setting")).unwrap();
    near(&r["answer"]["best"], 0.25);
}

#[test]
fn a_refused_question_names_the_row_and_the_reason() {
    let base = shim(0.0, &json!(null), "setting");
    let with = |pointer: &str, value: Value| {
        let mut p = base.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        p
    };
    let adjust = |value: Value| with("/definition/variables/1/adjust", value);
    let mut named = with("/definition/measures/0/equation/linear", json!([{"variable": "gap", "factor": 1}]));
    let independent = "measure `Remaining space`: `Shim` has the factor 0, so no setting can change the result";
    assert_eq!(refusal(&named), independent);
    named["definition"]["name"] = json!("Spring seat");
    assert_eq!(refusal(&named), format!("study `Spring seat`, {independent}"));
    let shape = "give `choices`, or `from` and `to` with or without `step`";
    let no_unit = "needs a unit, such as \"0.25 mm\"";
    for (value, why) in [
        (json!({"choices": []}), "`choices` must contain at least 1 size".to_string()),
        (json!({"choices": vec!["1 mm"; 1001]}), "at most 1000 sizes can be tried".into()),
        (json!({"choices": ["0.2 mm", "0.25"]}), format!("choice 2: {no_unit}")),
        (json!({"from": "0", "to": "1 mm"}), format!("`from`: {no_unit}")),
        (json!({"from": "0 mm", "to": "1 mm", "step": "1e-300 mm"}), "at most 1000 sizes can be tried".into()),
        (json!({"from": "1 mm", "to": "0 mm"}), "`from` must be <= `to`".into()),
        (json!({"choices": ["1 mm"], "from": "0 mm", "to": "1 mm"}), shape.into()),
        (json!({"from": "1 mm"}), shape.into()),
        (json!({}), shape.into()),
    ] {
        assert_eq!(refusal(&adjust(value.clone())), format!("row 2 `Shim`: `adjust`: {why}"), "{value}");
    }
    let mut unlimited = base.clone();
    let needed = "measure `Remaining space`: `requirement` is needed to solve for a variable";
    for requirement in [json!(null), json!({"target": "0.2 mm"})] {
        unlimited["definition"]["measures"][0]["requirement"] = requirement;
        assert_eq!(refusal(&unlimited), needed);
    }
    let zero = with("/definition/measures/0/equation/linear/1/factor", json!(0));
    assert_eq!(refusal(&zero), independent);
    let mut p = base.clone();
    p["measure"] = json!("gap");
    assert_eq!(refusal(&p), "`measure`: `gap` is not defined in this study");
    assert_eq!(refusal(&with("/variable", json!("Shim"))), "`variable`: `Shim` is not defined in this study");
    let insrt = with("/definition/measures/0/equation/linear/1/variable", json!("shm"));
    assert_eq!(refusal(&insrt), "measure `Remaining space`, row 2: variable `shm` is not defined in this study");

    let mut two = base.clone();
    let mut second = two["definition"]["measures"][0].clone();
    (second["id"], second["name"]) = (json!("other"), json!("Other"));
    two["definition"]["measures"].as_array_mut().unwrap().push(second);
    assert_eq!(refusal(&two), "`measure`: name one, the study has 2");
    two["measure"] = json!("other");
    assert_eq!(run(&two)["measure"], "other");
    let e = refusal(&adjust(json!({"choice": ["0.2 mm"]})));
    assert!(e.contains("choice"), "{e}");
}
