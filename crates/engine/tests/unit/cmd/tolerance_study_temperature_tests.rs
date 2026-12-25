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

/// A 100 mm bore (12 µm/(m·K)) and a 99.95 mm shaft (23 µm/(m·K)) at 20 °C, with `more` parameters.
fn fit(more: Value) -> Value {
    let mut p = json!({
        "variables": [
            {"name": "Bore", "nominal": 100, "part": "Housing", "expansion": 12},
            {"name": "Shaft", "nominal": 99.95, "part": "Rotor", "expansion": 23}
        ],
        "closing_dimensions": [{
            "name": "Gap",
            "equation": {"kind": "linear", "terms": [{"variable": "Bore"}, {"variable": "Shaft", "coefficient": -1}]},
            "requirement": {"min": 0}
        }]
    });
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

/// The example of #36599: 100 x 1.0006 = 100.06 and 99.95 x 1.00115 = 100.0649425 at 70 °C, so the
/// gap goes from 0.05 to -0.0049425. It falls by 0.00109885 a degree: 0 at 20 + 0.05 / 0.00109885.
#[test]
fn the_bore_and_shaft_example_loses_its_gap() {
    let r = run(&fit(json!({"temperature": {"at": 70}})));
    assert_eq!((&r["satisfied"], &r["reference_temperature"]), (&json!(false), &json!(20.0)));
    near(&r["variables"][0]["nominal_at_max_temperature"], 100.06);
    near(&r["variables"][1]["nominal_at_max_temperature"], 100.064_942_5);
    let gap = &r["closing_dimensions"][0];
    near(&gap["reference"]["nominal"], 0.05);
    for side in ["min", "max"] {
        near(&gap[side]["value"], -0.004_942_5);
        near(&gap[side]["nominal"], -0.004_942_5);
        assert_eq!(gap[side]["temperatures"], json!([{"temperature": 70.0}]));
    }
    let [violation] = gap["violations"].as_array().unwrap().as_slice() else { panic!("{gap:#}") };
    near(&violation["by"], 0.004_942_5);
    assert_eq!((&violation["limit"], &violation["nominal_outside"]), (&json!("min"), &json!(true)));
    let [crossing] = gap["crossings"].as_array().unwrap().as_slice() else { panic!("{gap:#}") };
    assert_eq!((&crossing["limit"], &crossing["violated"]), (&json!("min"), &json!("above")));
    assert!((crossing["temperature"].as_f64().unwrap() - 65.502).abs() < 1e-3, "{crossing}");
}

/// Only the bore at 70 °C: 100.06 - 99.95 = 0.11.
#[test]
fn heating_only_the_bore_opens_the_gap() {
    let r = run(&fit(json!({"part_temperatures": [{"part": "Housing", "temperature": {"at": 70}}]})));
    assert_eq!(r["satisfied"], true);
    let gap = &r["closing_dimensions"][0];
    near(&gap["min"]["value"], 0.11);
    near(&gap["max"]["value"], 0.11);
    assert_eq!(gap["min"]["temperatures"], json!([{"temperature": 20.0}, {"part": "Housing", "temperature": 70.0}]));
    assert_eq!((&r["variables"][0]["part"], r["variables"][1].get("part")), (&json!("Housing"), None));
}

/// 20 to 70 °C for both together gives -0.0049425 to 0.05, a range for each part
/// 100 - 100.0649425 = -0.0649425 to 0.11.
#[test]
fn one_shared_range_is_not_a_range_for_each_part() {
    let range = json!({"min": 20, "max": 70});
    let shared = run(&fit(json!({"temperature": range})));
    let apart = run(&fit(json!({"part_temperatures": [{"part": "Housing", "temperature": range}, {"part": "Rotor", "temperature": range}]})));
    for (r, min, max) in [(&shared, -0.004_942_5, 0.05), (&apart, -0.064_942_5, 0.11)] {
        near(&r["closing_dimensions"][0]["min"]["value"], min);
        near(&r["closing_dimensions"][0]["max"]["value"], max);
    }
}

#[test]
fn a_refused_case_names_the_row_and_the_reason() {
    let hot = || fit(json!({"temperature": {"at": 70}}));
    let mut missing = hot();
    missing["variables"][1].as_object_mut().unwrap().remove("expansion");
    let mut crossed = hot();
    crossed["variables"][1]["tolerance"] = json!(-1);
    let mut term = hot();
    term["closing_dimensions"][0]["equation"]["terms"][1]["variable"] = json!("Shft");
    let parts = |list: Value| fit(json!({"part_temperatures": list}));
    let at = |part: &str| json!({"part": part, "temperature": {"at": 70}});
    for (p, why) in [
        (missing, "variables[1] (`Shaft`): `expansion` is missing: give its coefficient of expansion in µm/(m·K)"),
        (crossed, "variables[1] (`Shaft`): `tolerance` must be finite and >= 0"),
        (term, "closing_dimensions[0] (`Gap`): terms[1]: the study has no variable `Shft`"),
        (fit(json!({})), "give `temperature`, `part_temperatures` or both"),
        (fit(json!({"temperature": {"at": 70, "max": 80}})), "`temperature`: give `at`, or `min` and `max`"),
        (fit(json!({"temperature": {"min": 70}})), "`temperature`: give `at`, or `min` and `max`"),
        (fit(json!({"temperature": {"min": 70, "max": 20}})), "`temperature`: `min` must be <= `max`"),
        (parts(json!([at("Housing"), {"part": "Rotor", "temperature": {}}])), "part_temperatures[1] (`Rotor`): give `at`, or `min` and `max`"),
        (parts(json!([at("Lid")])), "part_temperatures[0] (`Lid`): no variable belongs to this part"),
        (parts(json!([at("Rotor"), at(" Rotor ")])), "part_temperatures[1] (`Rotor`): part_temperatures[0] gives the same part"),
        (parts(json!(vec![at("Rotor"); 257])), "`part_temperatures` accepts at most 256 items"),
    ] {
        assert_eq!(refusal(&p), why, "{p}");
    }
}
