//! `tolerance.study.temperature` (#36599): the reply against hand-derived values, and what it refuses.

use serde_json::Value;
use solidcraft_derive::json;

const CMD: &str = "tolerance.study.temperature";

fn run(p: &Value) -> Value {
    crate::session().execute(CMD, p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refusal(p: &Value) -> String {
    let e = crate::session().execute(CMD, p).unwrap_err().to_string();
    e.strip_prefix("invalid parameters for `tolerance.study.temperature`: ").unwrap_or_else(|| panic!("{e}")).to_string()
}

fn near(v: &Value, want: f64) {
    assert!((v.as_f64().unwrap() - want).abs() < 1e-10, "{v} is not {want}");
}

/// A 100 mm bore (12 µm/(m·K)) and a 99.95 mm shaft (23 µm/(m·K)) at 20 °C, both ±`tolerance` mm,
/// in the given case.
fn fit(tolerance: f64, case: Value) -> Value {
    let size = |id: &str, name: &str, nominal: &str, expansion: Value| {
        let limits = json!({"deviations": {"lower": format!("-{tolerance} mm"), "upper": format!("{tolerance} mm")}});
        json!({"id": id, "name": name, "nominal": {"expression": nominal}, "limits": limits, "expansion": expansion})
    };
    json!({
        "definition": {
            "name": "Shaft in bore",
            "variables": [
                size("bore", "Bore", "100 mm", json!({"per_k": 0.000012})),
                size("shaft", "Shaft", "99.95 mm", json!({"per_k": 0.000023, "note": "supplier sheet"}))
            ],
            "measures": [{
                "id": "gap",
                "name": "Gap",
                "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "shaft", "factor": -1}]},
                "requirement": {"lower": "0 mm"}
            }]
        },
        "case": case
    })
}

fn at(value: f64) -> Value {
    json!({"value": value, "unit": "C"})
}

/// The example of #36599: 100 x 1.0006 = 100.06 and 99.95 x 1.00115 = 100.0649425 at 70 °C, so the
/// gap goes from 0.05 to -0.0049425. It falls by 0.00109885 a degree: 0 at 20 + 0.05 / 0.00109885.
#[test]
fn the_bore_and_shaft_example_loses_its_gap() {
    // 70 °C is 158 °F and 343.15 K.
    for temperature in [at(70.0), json!({"value": 158, "unit": "F"}), json!({"value": 343.15, "unit": "K"})] {
        let r = run(&fit(0.0, json!({"temperature": temperature})));
        assert_eq!((&r["satisfied"], &r["reference_temperature"]), (&json!(false), &json!(20.0)));
        near(&r["variables"][0]["nominal_at_max_temperature"], 100.06);
        near(&r["variables"][1]["nominal_at_max_temperature"], 100.064_942_5);
        assert_eq!(r["variables"][1]["expansion"], json!({"per_k": 0.000023, "note": "supplier sheet"}));
        let gap = &r["measures"][0];
        assert_eq!((&gap["bound"], &gap["status"]), (&json!("proven"), &json!("violated")));
        near(&gap["margins"]["lower"], -0.004_942_5);
        near(&gap["reference"]["nominal"], 0.05);
        for side in ["lower", "upper"] {
            near(&gap[side]["value"], -0.004_942_5);
            near(&gap[side]["nominal"], -0.004_942_5);
            near(&gap[side]["temperatures"][0]["temperature"], 70.0);
            assert!(gap[side]["temperatures"][0].get("variables").is_none(), "{gap:#}");
            assert_eq!((&gap[side]["growth"][0]["variable"], &gap[side]["growth"][1]["variable"]), (&json!("bore"), &json!("shaft")));
            near(&gap[side]["growth"][0]["shift"], 0.06);
            near(&gap[side]["growth"][1]["shift"], -0.114_942_5);
        }
        let [violation] = gap["violations"].as_array().unwrap().as_slice() else { panic!("{gap:#}") };
        near(&violation["by"], 0.004_942_5);
        assert_eq!((&violation["limit"], &violation["nominal_outside"]), (&json!("lower"), &json!(true)));
        let [worst, nominal] = gap["crossings"].as_array().unwrap().as_slice() else { panic!("{gap:#}") };
        assert_eq!((&worst["value"], &nominal["value"]), (&json!("worst_case"), &json!("nominal")));
        for crossing in [worst, nominal] {
            assert_eq!((&crossing["limit"], &crossing["violated"]), (&json!("lower"), &json!("above")));
            assert!((crossing["temperature"].as_f64().unwrap() - 65.502).abs() < 1e-3, "{crossing}");
        }
    }
}

/// The table of the concept, both ±0.01, worst cases to four decimals. 20 to 70 °C for each
/// variable on its own adds what no shared range reaches: 99.99 - 99.96 x 1.00115 = -0.084954 to
/// 100.01 x 1.0006 - 99.94 = 0.130006.
#[test]
fn the_worst_case_follows_the_temperatures() {
    let range = json!({"from": 20, "to": 70, "unit": "C"});
    let hot_bore = json!([{"variables": ["bore"], "temperature": at(70.0)}]);
    let apart = json!([{"variables": ["bore"], "temperature": range}, {"variables": ["shaft"], "temperature": range}]);
    for (temperatures, min, max, met) in [
        (json!({"temperature": at(20.0)}), 0.03, 0.07, true),
        (json!({"temperature": at(70.0)}), -0.024_960, 0.015_075, false),
        (json!({"temperature": range}), -0.024_960, 0.07, false),
        (json!({"other_temperatures": hot_bore}), 0.09, 0.130_006, true),
        (json!({"other_temperatures": apart}), -0.084_954, 0.130_006, false),
    ] {
        let r = run(&fit(0.01, temperatures.clone()));
        let gap = &r["measures"][0];
        for (side, want) in [("lower", min), ("upper", max)] {
            assert!((gap[side]["value"].as_f64().unwrap() - want).abs() < 1.1e-5, "{temperatures}: {side} is not {want}: {gap:#}");
        }
        assert_eq!(r["satisfied"], met, "{temperatures}");
    }
}

/// Only the bore at 70 °C: 100.06 - 99.95 = 0.11.
#[test]
fn heating_only_the_bore_opens_the_gap() {
    let r = run(&fit(0.0, json!({"other_temperatures": [{"variables": ["bore"], "temperature": at(70.0)}]})));
    assert_eq!(r["satisfied"], true);
    let gap = &r["measures"][0];
    near(&gap["lower"]["value"], 0.11);
    near(&gap["upper"]["value"], 0.11);
    assert_eq!(gap["lower"]["temperatures"], json!([{"temperature": 20.0}, {"variables": ["bore"], "temperature": 70.0}]));
}

/// 20 to 70 °C for both together gives -0.0049425 to 0.05, a range for each
/// 100 - 100.0649425 = -0.0649425 to 0.11.
#[test]
fn one_shared_range_is_not_a_range_for_each_variable() {
    let range = json!({"from": 20, "to": 70, "unit": "C"});
    let shared = run(&fit(0.0, json!({"temperature": range})));
    let apart = json!([{"variables": ["bore"], "temperature": range}, {"variables": ["shaft"], "temperature": range}]);
    let apart = run(&fit(0.0, json!({"other_temperatures": apart})));
    for (r, min, max) in [(&shared, -0.004_942_5, 0.05), (&apart, -0.064_942_5, 0.11)] {
        near(&r["measures"][0]["lower"]["value"], min);
        near(&r["measures"][0]["upper"]["value"], max);
    }
}

/// 70 °C counted from a reference of 293.15 K is the same case.
#[test]
fn the_definition_brings_its_reference_temperature() {
    let mut p = fit(0.0, json!({"temperature": at(70.0)}));
    p["definition"]["reference_temperature"] = json!({"value": 293.15, "unit": "K"});
    near(&run(&p)["measures"][0]["lower"]["value"], -0.004_942_5);
    p["definition"]["reference_temperature"] = at(70.0);
    let r = run(&p);
    near(&r["measures"][0]["lower"]["value"], 0.05);
    assert_eq!(r["measures"][0]["status"], "met");
    // `tolerance.study.evaluate` takes the same definition and stays at the reference temperature.
    let cold = crate::session().execute("tolerance.study.evaluate", &json!({"definition": p["definition"]})).unwrap();
    near(&cold["measures"][0]["nominal"], 0.05);
}

#[test]
fn a_refused_case_names_the_row_and_the_reason() {
    let hot = || fit(0.0, json!({"temperature": at(70.0)}));
    let shaft = |key: &str, value: Value| {
        let mut p = hot();
        p["definition"]["variables"][1][key] = value;
        p
    };
    let mut missing = hot();
    missing["definition"]["variables"][1].as_object_mut().unwrap().remove("expansion");
    let mut term = hot();
    term["definition"]["measures"][0]["equation"]["linear"][1]["variable"] = json!("shft");
    let temperature = |t: Value| fit(0.0, json!({"temperature": t}));
    let others = |list: Value| fit(0.0, json!({"other_temperatures": list}));
    let warm = |ids: Value| json!({"variables": ids, "temperature": at(70.0)});
    for (p, why) in [
        (missing.clone(), "row 2 `Shaft`: no expansion data. Enter a value or set it to `none`"),
        (shaft("expansion", json!({"per_k": 23})), "row 2 `Shaft`: `per_k` must be between -0.001 and 0.001 per kelvin (12 µm/(m·K) is 0.000012)"),
        (shaft("expansion", json!({"per_k": 0, "note": "x".repeat(201)})), "row 2 `Shaft`: `note` must have at most 200 characters"),
        (
            shaft("limits", json!({"sizes": {"lower": "100 mm", "upper": "99 mm"}})),
            "row 2 `Shaft`: the smallest size (100) must be <= the largest size (99)",
        ),
        (term, "measure `Gap`, row 2: variable `shft` is not defined in this study"),
        (fit(0.0, json!({})), "`case`: give `temperature`, `other_temperatures` or both"),
        (temperature(json!({"value": 70, "to": 80, "unit": "C"})), "`temperature`: give `value`, or `from` and `to`"),
        (temperature(json!({"from": 70, "unit": "C"})), "`temperature`: give `value`, or `from` and `to`"),
        (temperature(json!({"from": 70, "to": 20, "unit": "C"})), "`temperature`: `from` must be <= `to`"),
        (temperature(json!({"value": -1, "unit": "K"})), "`temperature`: a temperature must be between -273.15 °C (absolute zero) and 2000 °C"),
        (others(json!([warm(json!(["lid"]))])), "`other_temperatures`, entry 1: variable `lid` is not defined in this study"),
        (others(json!([warm(json!([]))])), "`other_temperatures`, entry 1: `variables` must name at least 1 variable"),
        (
            others(json!([warm(json!(["shaft"])), warm(json!(["bore", "shaft"]))])),
            "`other_temperatures`, entry 2: entry 1 already gives a temperature for `Shaft`",
        ),
        (others(json!([warm(json!(vec!["shaft"; 257]))])), "`other_temperatures`, entry 1: `variables` accepts at most 256 items"),
        (others(json!(vec![warm(json!(["shaft"])); 257])), "`other_temperatures` accepts at most 256 items"),
    ] {
        assert_eq!(refusal(&p), why, "{p}");
    }
    for (p, part) in [
        (shaft("expansion", json!({"per_K": 0.000023})), "`expansion` must be"),
        (shaft("expansion", json!("zero")), "`expansion` must be"),
        (temperature(json!({"value": 70})), "unit"),
        (fit(0.0, json!({"temprature": at(70.0)})), "temprature"),
    ] {
        let e = refusal(&p);
        assert!(e.contains(part), "{e}");
    }
    // At the reference temperature nothing grows, so the data is not needed; `none` is data.
    missing["case"]["temperature"] = json!({"value": 68, "unit": "F"});
    let r = run(&missing);
    near(&r["measures"][0]["lower"]["value"], 0.05);
    assert_eq!(r["measures"][0]["crossings"], json!([]));
    near(&run(&shaft("expansion", json!("none")))["measures"][0]["lower"]["value"], 0.11);
}
