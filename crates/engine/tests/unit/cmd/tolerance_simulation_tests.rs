//! `tolerance.study.simulate` (#36593): counts against hand-derived rates, and what it refuses.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::progress::{Progress, watch};

use crate::EngineError;

const CMD: &str = "tolerance.study.simulate";

fn run(p: &Value) -> Value {
    crate::session().execute(CMD, p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// 30 ±0.3 less 29.6 ±0.4, both normal by default: 0.4 with a sigma of 0.166667.
fn gap(requirement: Value) -> Value {
    json!({"definition": {
        "name": "Insert in housing",
        "variables": [
            {"id": "housing", "nominal": {"expression": "30 mm"}, "limits": {"deviations": {"lower": "-0.3 mm", "upper": "0.3 mm"}}},
            {"id": "insert", "name": "Insert", "nominal": {"expression": "29.6 mm"}, "limits": {"deviations": {"lower": "-0.4 mm", "upper": "0.4 mm"}}}
        ],
        "measures": [{
            "id": "gap",
            "equation": {"linear": [{"variable": "housing", "factor": 1}, {"variable": "insert", "factor": -1}]},
            "requirement": requirement
        }]
    }})
}

/// 8,198 ppm below 0 and 159 above 1: 82 ±9 and 1.6 ±1.3 of 10,000, each within five standard
/// errors. The same request gives the same reply, another seed another.
#[test]
fn a_run_counts_failures_and_repeats() {
    let mut p = gap(json!({"lower": "0 mm", "upper": "1 mm"}));
    let r = run(&p);
    assert_eq!((&r["trials"], &r["completed"], &r["seed"], &r["confidence"]), (&json!(10_000), &json!(10_000), &json!(42), &json!(0.95)));
    let d = &r["measures"][0];
    let (below, above) = (d["below"].as_u64().unwrap(), d["above"].as_u64().unwrap());
    assert!(below.abs_diff(82) < 45 && above < 9, "{below} and {above}");
    let counts = &r["assembly"];
    assert_eq!(counts, &d["counts"]);
    assert_eq!(counts["outside"], json!(below + above));
    assert_eq!(counts["good"].as_u64().unwrap() + below + above, 10_000);
    assert_eq!((&counts["not_assembled"], &counts["unsolved"]), (&json!(0), &json!(0)));
    let ppm = |key: &str| counts[key].as_f64().unwrap();
    assert!(ppm("failed_ppm_at_least") < ppm("failed_ppm_min") && ppm("failed_ppm_max") < ppm("failed_ppm_at_most"));
    assert!((d["values"]["mean"].as_f64().unwrap() - 0.4).abs() < 5.0 / 600.0, "{d}");
    assert!((d["values"]["p50"].as_f64().unwrap() - 0.4).abs() < 0.02, "{d}");
    assert_eq!(counts["one_sided"], false);
    assert_eq!(r["processes"].as_array().unwrap().len(), 2);

    assert_eq!(run(&p), r);
    // The other order of the variables draws the same parts.
    p["definition"]["variables"].as_array_mut().unwrap().reverse();
    assert_eq!(run(&p)["measures"], r["measures"]);
    p["seed"] = json!(43);
    assert_ne!(run(&p)["measures"], r["measures"]);
}

/// No failure in 10,000: `1 - 0.05^(1/10000)` = 299.53 ppm stand beside the zero.
#[test]
fn no_failure_shows_what_it_does_not_prove() {
    let r = run(&gap(json!({"lower": "-10 mm"})));
    let counts = &r["assembly"];
    assert_eq!((&counts["outside"], &counts["failed_ppm_max"], &counts["one_sided"]), (&json!(0), &json!(0.0), &json!(true)));
    assert!((counts["failed_ppm_at_most"].as_f64().unwrap() - 299.53).abs() < 0.01, "{r}");
}

/// The run stops at the watch that every long command heeds, and has no reply that could be taken
/// for a pass.
#[test]
fn a_cancelled_run_has_no_reply() {
    let mut p = gap(json!({"lower": "-10 mm"}));
    p["trials"] = json!(500_000);
    let progress = Arc::new(Progress::default());
    progress.cancel();
    let r = watch(progress, || crate::session().execute(CMD, &p));
    assert!(matches!(r, Err(EngineError::Cancelled(_))), "{r:?}");
}

#[test]
fn a_refused_run_names_the_command_and_the_row() {
    let refusal = |p: &Value| {
        let e = crate::session().execute(CMD, p).unwrap_err().to_string();
        e.strip_prefix("invalid parameters for `tolerance.study.simulate`: ").unwrap_or_else(|| panic!("{e}")).to_string()
    };
    let with = |key: &str, value: Value| {
        let mut p = gap(json!({"lower": "0 mm"}));
        p[key] = value;
        p
    };
    assert_eq!(refusal(&with("trials", json!(0))), "`trials` must be 1 to 500000");
    assert_eq!(refusal(&with("trials", json!(500_001))), "`trials` must be 1 to 500000");
    assert_eq!(refusal(&with("confidence", json!(1))), "`confidence` must be at least 0.8 and at most 0.999999");
    assert_eq!(refusal(&with("confidence", json!(0.79))), "`confidence` must be at least 0.8 and at most 0.999999");

    let mut p = gap(json!({"lower": "0 mm"}));
    p["definition"]["variables"][1]["process"] = json!("limits_only");
    assert_eq!(refusal(&p), "row 2 `Insert`: only its limits are known, so no parts can be drawn: give it another `process`");
    p["definition"]["variables"][1]["process"] = json!({"from_limits": {}});
    p["definition"]["variables"][1]["draw_number"] = json!(5);
    p["definition"]["variables"][0]["draw_number"] = json!(5);
    assert!(refusal(&p).starts_with("row 2 `Insert`: draws the same random values as row 1"));
    p["definition"]["variables"][1]["nominal"] = json!({"expression": "1 deg"});
    assert!(refusal(&p).starts_with("row 2 `Insert`: `nominal`: "));
    p = gap(json!({"lower": "2 mm", "upper": "1 mm"}));
    let mut huge = gap(json!(null));
    huge["definition"]["variables"][0]["nominal"] = json!({"expression": "1e305 mm"});
    assert_eq!(refusal(&huge), "measure `gap`: the values overflowed finite double precision");
    assert_eq!(refusal(&p), "measure `gap`: `requirement`: the lower limit (2) must be <= the upper limit (1)");
}

/// Two spreads of 0.1 that share all of it leave a gap of 0.4 every time.
#[test]
fn shared_effects_are_drawn_once_an_attempt() {
    let mut p = gap(json!({"lower": "0.399 mm", "upper": "0.401 mm"}));
    p["definition"]["variables"][1]["limits"] = p["definition"]["variables"][0]["limits"].clone();
    assert!(run(&p)["assembly"]["outside"].as_u64().unwrap() > 9_000);
    let acts_on = ["housing", "insert"].map(|id| json!({"variable": id, "factor": 1}));
    p["definition"]["shared_effects"] = json!([{"name": "Setup", "std_dev": "0.1 mm", "acts_on": acts_on}]);
    assert_eq!(run(&p)["assembly"]["good"], 10_000);
    p["definition"]["shared_effects"][0]["std_dev"] = json!("-1 mm");
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.ends_with("`tolerance.study.simulate`: shared effect `Setup`: `std_dev` must be finite and >= 0"), "{e}");
}

#[test]
fn a_drifting_mean_is_refused_with_its_row() {
    let mut p = gap(json!({"lower": "0 mm"}));
    p["definition"]["variables"][1]["process"] = json!({"from_limits": {"drift": "0.1 mm"}});
    let e = crate::session().execute(CMD, &p).unwrap_err().to_string();
    assert!(e.contains("`tolerance.study.simulate`: row 2 `Insert`: nobody knows how often its mean is where"), "{e}");
}
